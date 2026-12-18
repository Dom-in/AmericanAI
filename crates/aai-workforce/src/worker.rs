//! The background worker: keeps assigned work moving without anyone pressing
//! "start".
//!
//! Each pass looks at the task records and starts or resumes work where it
//! should happen, up to a concurrency limit:
//!
//! * assigned tasks that have not started;
//! * tasks in progress whose run is not being executed (after a restart);
//! * tasks waiting for a model, retried when the provider said a retry could
//!   succeed (its `retry-after`), otherwise with growing gaps so an exhausted
//!   provider is not hammered;
//! * tasks whose run held a tool call for approval, once that is decided.
//!
//! A task whose last attempt failed with an error is not retried before
//! `retry_max` has passed, whatever its status. The dispatcher never leaves
//! such a task `InProgress`: it returns to the status it had (`Assigned` if
//! it was in progress), so the retry picks it up again as fresh work.
//!
//! Nothing starts while the emergency stop is engaged, and nothing of an
//! employee held by an owner pause (company, department or employee; see
//! [`crate::pause`]) once [`Worker::with_pauses`] is set. A task is never worked
//! twice at once: the worker tracks what it is running, and the runtime
//! refuses a second executor for the same run.

use crate::dispatch::Dispatcher;
use crate::pause::{PauseBoard, PauseCheck, PauseHold, check_and_record, parked_by_pause};
use aai_core::id::{EmployeeId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_runtime::AgentStatus;
use aai_tasks::{TaskFilter, TaskService, TaskStatus};
use chrono::{DateTime, Utc};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// (task, resume, created, assignee)
type Candidate = (TaskId, bool, DateTime<Utc>, Option<EmployeeId>);

#[derive(Debug, Clone, Copy)]
pub struct WorkerConfig {
    /// Tasks worked at the same time across the whole workspace.
    pub max_concurrent: usize,
    /// Time between passes when run with [`Worker::spawn`].
    pub interval: Duration,
    /// First wait before retrying a task that is waiting for a model.
    pub retry_initial: Duration,
    /// Longest wait between retries of a waiting task.
    pub retry_max: Duration,
}

impl Default for WorkerConfig {
    fn default() -> Self {
        Self {
            max_concurrent: 4,
            interval: Duration::from_secs(5),
            retry_initial: Duration::from_secs(30),
            retry_max: Duration::from_secs(15 * 60),
        }
    }
}

/// Why a pass did or did not start something; for the activity view and tests.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PassReport {
    pub started: Vec<TaskId>,
    pub resumed: Vec<TaskId>,
    /// Tasks not retried yet because their back-off has not elapsed (waiting
    /// for a model, or failed with an error on their last attempt).
    pub backing_off: Vec<TaskId>,
    /// Eligible tasks left for a later pass because the worker was full.
    pub deferred: Vec<TaskId>,
    /// Tasks held because an owner pause covers their assignee (or the pause
    /// check failed). Left exactly as they are; picked up again once lifted.
    pub paused: Vec<(TaskId, PauseHold)>,
    pub emergency_stopped: bool,
}

#[derive(Debug, Clone)]
struct Backoff {
    next_at: DateTime<Utc>,
    gap: Duration,
}

#[derive(Default)]
struct State {
    running: HashSet<TaskId>,
    /// Assignee of each running task, for the between-steps pause board.
    running_for: HashMap<TaskId, EmployeeId>,
    backoff: HashMap<TaskId, Backoff>,
    last_error: HashMap<TaskId, String>,
}

#[derive(Clone)]
pub struct Worker {
    dispatcher: Dispatcher,
    tasks: TaskService,
    emergency_stop: Arc<AtomicBool>,
    cfg: WorkerConfig,
    state: Arc<Mutex<State>>,
    pauses: Option<(Arc<dyn PauseCheck>, PauseBoard)>,
    clock: Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>,
}

impl Worker {
    pub fn new(
        dispatcher: Dispatcher,
        tasks: TaskService,
        emergency_stop: Arc<AtomicBool>,
        cfg: WorkerConfig,
    ) -> Self {
        Self {
            dispatcher,
            tasks,
            emergency_stop,
            cfg,
            state: Arc::default(),
            pauses: None,
            clock: Arc::new(Utc::now),
        }
    }

    /// Replace the clock (tests).
    pub fn with_clock(mut self, clock: Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>) -> Self {
        self.clock = clock;
        self
    }

    /// Apply owner pauses: `check` is asked before any task is started or
    /// resumed, and `board` (shared with the engine's run control, see
    /// [`PauseBoard::control_after`]) is kept current for running work.
    pub fn with_pauses(mut self, check: Arc<dyn PauseCheck>, board: PauseBoard) -> Self {
        self.pauses = Some((check, board));
        self
    }

    /// Tasks being worked right now by this worker.
    pub fn running(&self) -> Vec<TaskId> {
        self.lock()
            .map(|s| s.running.iter().copied().collect())
            .unwrap_or_default()
    }

    /// The last error the worker hit for a task, if its most recent attempt failed.
    pub fn last_error(&self, task: TaskId) -> Option<String> {
        self.lock().ok()?.last_error.get(&task).cloned()
    }

    /// Forget a waiting task's back-off so the next pass retries it (for
    /// example after the owner adds an account or a cooldown is reset).
    pub fn retry_now(&self, task: TaskId) {
        if let Ok(mut s) = self.lock() {
            s.backoff.remove(&task);
        }
    }

    fn lock(&self) -> CoreResult<std::sync::MutexGuard<'_, State>> {
        self.state
            .lock()
            .map_err(|_| CoreError::Internal("worker state lock poisoned".into()))
    }

    /// One scheduling pass. Work it starts runs in the background; the
    /// returned report says what was started.
    pub async fn pass(&self) -> CoreResult<PassReport> {
        let mut report = PassReport::default();
        if self.emergency_stop.load(Ordering::SeqCst) {
            report.emergency_stopped = true;
            return Ok(report);
        }
        let now = (self.clock)();
        self.refresh_running_pauses().await?;

        let mut fresh = self
            .tasks
            .list_tasks(&TaskFilter::default().with_status(TaskStatus::Assigned))
            .await?;
        fresh.retain(|t| t.assignee.is_some());
        let in_progress = self
            .tasks
            .list_tasks(&TaskFilter::default().with_status(TaskStatus::InProgress))
            .await?;
        let waiting = self
            .tasks
            .list_tasks(&TaskFilter::default().with_status(TaskStatus::Waiting))
            .await?;

        // Oldest first, so nothing starves.
        let mut candidates: Vec<Candidate> = Vec::new();
        for t in fresh {
            candidates.push((t.id, false, t.created_at, t.assignee));
        }
        for t in in_progress {
            if let Some(run) = self.dispatcher.open_run(t.id).await?
                && (run.status != AgentStatus::Paused || parked_by_pause(&run))
                && run.status != AgentStatus::Blocked
            {
                candidates.push((
                    t.id,
                    true,
                    t.created_at,
                    t.assignee.or(Some(run.employee_id)),
                ));
            }
        }
        for t in waiting {
            let Some(run) = self.dispatcher.open_run(t.id).await? else {
                continue;
            };
            let resumable = match run.status {
                AgentStatus::WaitingForResources => true,
                // Only once a person has decided; until then there is nothing to do.
                AgentStatus::WaitingForApproval => {
                    self.dispatcher.engine().approval_decided(&run).await?
                }
                // Parked by an owner pause: resumed once it is lifted (checked below).
                AgentStatus::Paused => parked_by_pause(&run),
                _ => false, // paused by a person, or waiting on something else
            };
            if resumable {
                candidates.push((
                    t.id,
                    true,
                    t.created_at,
                    t.assignee.or(Some(run.employee_id)),
                ));
            }
        }
        // Back-off applies to every kind of candidate.
        {
            let s = self.lock()?;
            candidates.retain(|c| {
                let due = s.backoff.get(&c.0).is_none_or(|b| b.next_at <= now);
                if !due {
                    report.backing_off.push(c.0);
                }
                due
            });
        }
        candidates.sort_by_key(|c| c.2);

        for (task, resume, _, assignee) in candidates {
            {
                let s = self.lock()?;
                if s.running.contains(&task) {
                    continue;
                }
                if s.running.len() >= self.cfg.max_concurrent {
                    report.deferred.push(task);
                    continue;
                }
            }
            // At pick-up: an owner pause holds the task as it is.
            if let (Some((check, board)), Some(employee)) = (&self.pauses, assignee)
                && let Some(hold) = check_and_record(check.as_ref(), board, employee).await
            {
                tracing::debug!(%task, %employee, why = %hold.describe(), "task held by a pause");
                report.paused.push((task, hold));
                continue;
            }
            {
                let mut s = self.lock()?;
                // Re-checked: the lock was released for the pause check.
                if s.running.contains(&task) {
                    continue;
                }
                if s.running.len() >= self.cfg.max_concurrent {
                    report.deferred.push(task);
                    continue;
                }
                s.running.insert(task);
                if let Some(employee) = assignee {
                    s.running_for.insert(task, employee);
                }
            }
            if resume {
                report.resumed.push(task);
            } else {
                report.started.push(task);
            }
            let me = self.clone();
            tokio::spawn(async move { me.work(task).await });
        }
        Ok(report)
    }

    async fn work(&self, task: TaskId) {
        let result = self.dispatcher.work_on(task).await;
        let now = (self.clock)();
        let Ok(mut s) = self.lock() else {
            tracing::error!(%task, "worker state lock poisoned; task left marked as running");
            return;
        };
        s.running.remove(&task);
        s.running_for.remove(&task);
        match result {
            Ok(out)
                if out.task.status == TaskStatus::Waiting
                    && out.run.status == AgentStatus::WaitingForResources =>
            {
                // The provider's own retry-after when it gave one; otherwise
                // exponential. Measured on the engine's clock, applied on ours.
                let asked = out
                    .run
                    .state
                    .retry_at
                    .map(|at| (at - out.run.updated_at).to_std().unwrap_or(Duration::ZERO));
                let gap = asked.unwrap_or_else(|| {
                    s.backoff.get(&task).map_or(self.cfg.retry_initial, |b| {
                        (b.gap * 2).min(self.cfg.retry_max)
                    })
                });
                let next_at =
                    now + chrono::Duration::from_std(gap).unwrap_or(chrono::Duration::MAX);
                s.backoff.insert(task, Backoff { next_at, gap });
                s.last_error.remove(&task);
            }
            Ok(_) => {
                s.backoff.remove(&task);
                s.last_error.remove(&task);
            }
            Err(CoreError::Conflict(msg)) => {
                // Someone else is executing it; not an error of the task.
                tracing::debug!(%task, %msg, "task already being worked elsewhere");
            }
            Err(e) => {
                tracing::warn!(%task, error = %e, "worker could not work on task");
                s.last_error.insert(task, e.to_string());
                // Do not retry a failing task on every pass.
                let gap = self.cfg.retry_max;
                s.backoff.insert(
                    task,
                    Backoff {
                        next_at: now
                            + chrono::Duration::from_std(gap).unwrap_or(chrono::Duration::MAX),
                        gap,
                    },
                );
            }
        }
    }

    /// Re-check the pauses of the employees whose work is running, so the
    /// engine parks their runs at the next step boundary (fail closed).
    async fn refresh_running_pauses(&self) -> CoreResult<()> {
        let Some((check, board)) = &self.pauses else {
            return Ok(());
        };
        let employees: HashSet<EmployeeId> = self.lock()?.running_for.values().copied().collect();
        for employee in employees {
            check_and_record(check.as_ref(), board, employee).await;
        }
        Ok(())
    }

    /// Run passes until `shutdown` turns true. Errors in a pass are logged
    /// and the loop continues.
    pub fn spawn(
        self,
        mut shutdown: tokio::sync::watch::Receiver<bool>,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            loop {
                if *shutdown.borrow() {
                    break;
                }
                if let Err(e) = self.pass().await {
                    tracing::error!(error = %e, "worker pass failed");
                }
                tokio::select! {
                    _ = tokio::time::sleep(self.cfg.interval) => {}
                    changed = shutdown.changed() => if changed.is_err() { break },
                }
            }
        })
    }
}
