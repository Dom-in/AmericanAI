//! Review-capacity throttle: a company can hold new task starts while its
//! owner's review inbox is full (`CompanyPolicy::review_backlog_limit`, off
//! by default).
//!
//! The check sits in [`AppCore::start_task_work`] next to the pause and
//! overlap checks, so every path that starts work (the board, the boss,
//! wake timers, automations, retries) is covered. Only a task without an
//! unfinished run is held: work already under way, including a run waiting
//! for an approval, is never stopped or held by it. A held task is left as it
//! is, refused with the reason (`Err(Conflict)`), listed by
//! [`AppCore::work_review_waits`] for the board, and announced once in
//! Activity (`TaskUpdated`, change `held_by_review_backlog`).
//!
//! A follower started with the application watches for review decisions and
//! policy changes and starts held tasks again once the count is below the
//! limit (or the limit is turned off). Coordination only: none of this
//! grants or removes a permission.

use crate::AppCore;
use aai_core::id::{CompanyId, TaskId};
use aai_core::{CoreError, CoreResult, Event, EventKind};
use aai_tasks::Task;
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::json;
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// How often held tasks are looked at again even without an event (a
/// decision whose event was missed, or a lagged subscriber).
const RECHECK_EVERY: Duration = Duration::from_secs(30);

/// A task whose start waits because the company's review inbox is full.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReviewWait {
    pub task_id: TaskId,
    pub task_title: String,
    pub company_id: CompanyId,
    /// The company's limit when the task was held.
    pub limit: u32,
    /// Items in the review inbox when the task was last checked.
    pub waiting_for_review: usize,
    /// For people: why it waits and when it starts.
    pub reason: String,
    pub since: DateTime<Utc>,
}

/// In-memory list of review waits of the work layer.
#[derive(Clone, Default)]
pub(crate) struct ReviewWaits {
    waits: Arc<Mutex<HashMap<TaskId, ReviewWait>>>,
}

impl ReviewWaits {
    fn lock(&self) -> MutexGuard<'_, HashMap<TaskId, ReviewWait>> {
        // Plain data: a panicking holder leaves nothing half-updated that matters.
        self.waits.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Record a wait. True when it is new or its reason changed (worth
    /// announcing); the first `since` is kept.
    fn note(&self, mut wait: ReviewWait) -> bool {
        let mut all = self.lock();
        match all.get(&wait.task_id) {
            Some(old) if old.reason == wait.reason => false,
            Some(old) => {
                wait.since = old.since;
                all.insert(wait.task_id, wait);
                true
            }
            None => {
                all.insert(wait.task_id, wait);
                true
            }
        }
    }

    fn remove(&self, task: TaskId) -> Option<ReviewWait> {
        self.lock().remove(&task)
    }

    fn list(&self, company: Option<CompanyId>) -> Vec<ReviewWait> {
        let mut out: Vec<_> = self
            .lock()
            .values()
            .filter(|w| company.is_none_or(|c| w.company_id == c))
            .cloned()
            .collect();
        out.sort_by_key(|w| (w.since, w.task_id));
        out
    }

    fn companies(&self) -> BTreeSet<CompanyId> {
        self.lock().values().map(|w| w.company_id).collect()
    }
}

/// The reason shown on the board and returned to whoever tried to start.
pub fn wait_reason(limit: u32, waiting: usize) -> String {
    format!(
        "Waits: your review queue has {waiting} item(s) and this company holds new work at {limit}. It starts when the queue is below {limit}."
    )
}

/// Events after which the review inbox count or the limit may have changed.
fn may_release(kind: EventKind) -> bool {
    matches!(
        kind,
        EventKind::TaskStatusChanged
            | EventKind::TaskUpdated
            | EventKind::AgentResumed
            | EventKind::AgentStatusChanged
            | EventKind::AgentCompleted
            | EventKind::AgentFailed
            | EventKind::CompanyUpdated
            | EventKind::CompanyDeleted
            | EventKind::EmergencyResume
    )
}

impl AppCore {
    /// Held tool calls plus handed-in work waiting for review in `company`:
    /// the same two sources the review inbox lists.
    pub async fn review_inbox_count(&self, company: CompanyId) -> CoreResult<usize> {
        let approvals = self
            .tools
            .approvals()
            .list_pending(Some(company))
            .await?
            .len();
        let mut filter =
            aai_tasks::TaskFilter::default().with_status(aai_tasks::TaskStatus::Reviewing);
        filter.company = Some(company);
        let reviews = self.tasks.list_tasks(&filter).await?.len();
        Ok(approvals + reviews)
    }

    /// The start check: `Err(Conflict)` with the reason when the company's
    /// review inbox is at or over its limit and `task` would start new work.
    pub(crate) async fn hold_if_review_backlog(&self, task: &Task) -> CoreResult<()> {
        let limit = self
            .org
            .get_company(task.company)
            .await?
            .policy
            .review_backlog_limit;
        let Some(limit) = limit else {
            self.work.review.remove(task.id);
            return Ok(());
        };
        // Work already under way (an unfinished run) is never held here.
        if self.dispatcher.open_run(task.id).await?.is_some() {
            self.work.review.remove(task.id);
            return Ok(());
        }
        let waiting = self.review_inbox_count(task.company).await?;
        if waiting < limit as usize {
            self.work.review.remove(task.id);
            return Ok(());
        }
        let reason = wait_reason(limit, waiting);
        let wait = ReviewWait {
            task_id: task.id,
            task_title: task.title.clone(),
            company_id: task.company,
            limit,
            waiting_for_review: waiting,
            reason: reason.clone(),
            since: aai_core::now(),
        };
        if self.work.review.note(wait) {
            self.bus.publish(Event::new(
                EventKind::TaskUpdated,
                format!(
                    "Work on \"{}\" waits for the review queue: {reason}",
                    task.title
                ),
                json!({
                    "task_id": task.id, "company_id": task.company,
                    "change": "held_by_review_backlog",
                    "limit": limit, "waiting_for_review": waiting,
                }),
            ));
        }
        Err(CoreError::Conflict(format!(
            "\"{}\" was not started: {reason}",
            task.title
        )))
    }

    /// Tasks waiting for the review queue right now, oldest first; one
    /// company or all.
    pub fn work_review_waits(&self, company: Option<CompanyId>) -> Vec<ReviewWait> {
        self.work.review.list(company)
    }

    /// Start again the held tasks of `company` when its review inbox is below
    /// the limit, or the limit is off. Returns the tasks that started.
    pub async fn release_review_waits(&self, company: CompanyId) -> CoreResult<Vec<TaskId>> {
        let waits = self.work.review.list(Some(company));
        if waits.is_empty() || self.is_stopped() {
            return Ok(Vec::new());
        }
        let limit = match self.org.get_company(company).await {
            Ok(c) => c.policy.review_backlog_limit,
            Err(aai_org::OrgError::CompanyNotFound(_)) => {
                for w in &waits {
                    self.work.review.remove(w.task_id);
                }
                return Ok(Vec::new());
            }
            Err(e) => return Err(e.into()),
        };
        let mut room = match limit {
            None => usize::MAX,
            Some(n) => (n as usize).saturating_sub(self.review_inbox_count(company).await?),
        };
        let mut started = Vec::new();
        // Oldest first; each start is checked again in full (pauses, overlap,
        // concurrency), and one that is refused for another reason is left to
        // that reason's own hold.
        for w in waits {
            if room == 0 {
                break;
            }
            self.work.review.remove(w.task_id);
            if self.is_task_running(w.task_id) {
                continue;
            }
            match self.start_task_work(w.task_id).await {
                Ok(_) => {
                    started.push(w.task_id);
                    room -= 1;
                }
                Err(e) => {
                    tracing::info!(task = %w.task_id, error = %e, "a task held for the review queue was not started yet");
                }
            }
        }
        Ok(started)
    }

    /// Follow events for the life of the process and release held tasks
    /// when their company's review queue may have shrunk.
    pub(crate) fn spawn_review_throttle_follower(&self) {
        let core = self.clone();
        let mut rx = self.bus.subscribe();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(RECHECK_EVERY);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                let check = tokio::select! {
                    ev = rx.recv() => match ev {
                        Ok(ev) => may_release(ev.kind),
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => true,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    },
                    _ = tick.tick() => true,
                };
                if !check {
                    continue;
                }
                for company in core.work.review.companies() {
                    if let Err(e) = core.release_review_waits(company).await {
                        tracing::warn!(company = %company, error = %e, "could not look at tasks held for the review queue");
                    }
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait(task: TaskId, company: CompanyId, reason: &str) -> ReviewWait {
        ReviewWait {
            task_id: task,
            task_title: "t".into(),
            company_id: company,
            limit: 2,
            waiting_for_review: 2,
            reason: reason.into(),
            since: Utc::now(),
        }
    }

    #[test]
    fn a_wait_is_announced_once_per_reason_and_keeps_its_first_time() {
        let s = ReviewWaits::default();
        let (task, company) = (TaskId::new(), CompanyId::new());
        let first = wait(task, company, "a");
        let since = first.since;
        assert!(s.note(first));
        assert!(!s.note(wait(task, company, "a")));
        assert!(s.note(wait(task, company, "b")));
        assert_eq!(s.list(Some(company))[0].since, since);
        assert!(s.list(Some(CompanyId::new())).is_empty());
        assert_eq!(s.companies().len(), 1);
        assert!(s.remove(task).is_some());
        assert!(s.list(None).is_empty());
    }

    #[test]
    fn the_reason_names_the_queue_and_the_limit() {
        let r = wait_reason(3, 4);
        assert!(r.starts_with("Waits: your review queue"), "{r}");
        assert!(r.contains("4 item(s)") && r.contains("below 3"), "{r}");
    }
}
