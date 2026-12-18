//! Human control at the data layer: pausing and resuming the work in a scope.
//!
//! A pause moves every task in scope that is in motion to `Paused`,
//! remembering where each one was; a resume puts them back. Nothing here
//! talks to agents: the outcome says which paused tasks were being worked on
//! so the application can pause (and later restart) their runs.

use super::TaskService;
use crate::actor::Actor;
use crate::error::TaskError;
use crate::model::{PauseInfo, PauseScope, StatusReason, Task};
use crate::repo::TaskFilter;
use crate::status::TaskStatus;
use aai_core::id::{EmployeeId, TaskId};
use serde::{Deserialize, Serialize};

/// One task a pause put on hold.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PausedTask {
    pub task: TaskId,
    pub title: String,
    /// The status it was paused from (and will return to).
    pub from: TaskStatus,
    pub assignee: Option<EmployeeId>,
    /// It was being worked on (InProgress, Reviewing or Testing) when paused:
    /// the application should pause the assignee's run.
    pub was_active: bool,
}

/// What a pause did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PauseOutcome {
    pub scope: PauseScope,
    /// Newly held tasks.
    pub paused: Vec<PausedTask>,
    /// Tasks in scope that were already paused (their earlier hold is kept as it was).
    pub already_paused: Vec<TaskId>,
    /// Failed tasks in scope. They are not in motion and are left as they
    /// are; a retry remains an explicit decision.
    pub not_held: Vec<TaskId>,
}

impl PauseOutcome {
    /// The paused tasks that were being worked on: the runs to pause.
    pub fn active(&self) -> Vec<&PausedTask> {
        self.paused.iter().filter(|p| p.was_active).collect()
    }
}

/// One task a resume put back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResumedTask {
    pub task: TaskId,
    pub title: String,
    /// The status it has now.
    pub to: TaskStatus,
    pub assignee: Option<EmployeeId>,
    /// It is back in a work status: the application should resume the assignee's run.
    pub resumes_work: bool,
}

/// What a resume did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResumeOutcome {
    pub scope: PauseScope,
    pub resumed: Vec<ResumedTask>,
    /// Paused tasks in scope that this resume does not lift: they were paused
    /// with a narrower or unrelated scope (see [`PauseScope::lifts`]).
    pub still_held: Vec<TaskId>,
}

impl TaskService {
    /// Put every task in `scope` that is in motion on hold.
    ///
    /// Affected: every task of the scope that is not Completed, Cancelled,
    /// Failed or already Paused. For [`PauseScope::Task`] the scope is the
    /// task and all its descendants. Each held task becomes `Paused` and
    /// remembers its status, reason, phase and custom column; time tracking
    /// stops for it. A pause is never lifted automatically and it only covers
    /// tasks that exist now: tasks created later are not paused.
    ///
    /// An employee may only pause a single task (with its subtasks), and
    /// only as the responsible manager, not the assignee, of every task the
    /// pause would hold; otherwise nothing is paused and `NotAuthorised` is
    /// returned. The same applies to [`Self::resume_tasks`].
    pub async fn pause_tasks(
        &self,
        scope: PauseScope,
        actor: Actor,
        reason: impl Into<String>,
    ) -> Result<PauseOutcome, TaskError> {
        let svc = self.acting_as(actor);
        let reason = Some(reason.into().trim().to_string()).filter(|r| !r.is_empty());
        let _guard = svc.lock().await;
        if svc.actor().employee().is_some() {
            let tasks = svc.employee_scope(scope).await?;
            for task in tasks.iter().filter(|t| {
                !t.status.is_terminal()
                    && !matches!(t.status, TaskStatus::Paused | TaskStatus::Failed)
            }) {
                svc.check_status_change(task, TaskStatus::Paused)?;
            }
        }
        let mut outcome = PauseOutcome {
            scope,
            paused: Vec::new(),
            already_paused: Vec::new(),
            not_held: Vec::new(),
        };
        for mut task in svc.tasks_in_scope(scope).await? {
            match task.status {
                TaskStatus::Paused => outcome.already_paused.push(task.id),
                TaskStatus::Failed => outcome.not_held.push(task.id),
                s if s.is_terminal() => {}
                from => {
                    svc.hold(&mut task, scope, reason.clone()).await?;
                    outcome.paused.push(PausedTask {
                        task: task.id,
                        title: task.title.clone(),
                        from,
                        assignee: task.assignee,
                        was_active: from.is_work(),
                    });
                }
            }
        }
        Ok(outcome)
    }

    /// Lift the holds in `scope` and restore each task to what it was.
    ///
    /// A resume lifts holds placed with the same scope or a broader one
    /// ([`PauseScope::lifts`]); resuming a single task always lifts its hold.
    /// A restored task that has not started is re-checked against its
    /// dependencies, and one that had an owner it has since lost returns to
    /// Ready instead of Assigned/InProgress.
    pub async fn resume_tasks(
        &self,
        scope: PauseScope,
        actor: Actor,
    ) -> Result<ResumeOutcome, TaskError> {
        let svc = self.acting_as(actor);
        let _guard = svc.lock().await;
        if svc.actor().employee().is_some() {
            let tasks = svc.employee_scope(scope).await?;
            for task in tasks.iter().filter(|t| {
                t.status == TaskStatus::Paused
                    && t.pause.as_ref().is_none_or(|p| scope.lifts(p.scope))
            }) {
                let to = task.pause.as_ref().map_or(TaskStatus::Planned, |p| p.from);
                svc.check_status_change(task, to)?;
            }
        }
        let mut outcome = ResumeOutcome {
            scope,
            resumed: Vec::new(),
            still_held: Vec::new(),
        };
        for mut task in svc.tasks_in_scope(scope).await? {
            if task.status != TaskStatus::Paused {
                continue;
            }
            let lifts = task.pause.as_ref().is_none_or(|p| scope.lifts(p.scope));
            if !lifts {
                outcome.still_held.push(task.id);
                continue;
            }
            svc.release(&mut task).await?;
            outcome.resumed.push(ResumedTask {
                task: task.id,
                title: task.title.clone(),
                to: task.status,
                assignee: task.assignee,
                resumes_work: task.status.is_work(),
            });
        }
        Ok(outcome)
    }

    /// Place a hold on one task. The caller holds the write lock.
    pub(crate) async fn hold(
        &self,
        task: &mut Task,
        scope: PauseScope,
        reason: Option<String>,
    ) -> Result<(), TaskError> {
        if !task.status.can_pause() {
            return Err(TaskError::InvalidTransition {
                from: task.status,
                to: TaskStatus::Paused,
            });
        }
        task.pause = Some(PauseInfo {
            from: task.status,
            from_reason: task.status_reason.clone(),
            from_phase: task.phase.clone(),
            from_custom_status: task.custom_status,
            scope,
            by: self.actor(),
            reason: reason.clone(),
            at: self.now(),
        });
        let message = reason.unwrap_or_else(|| format!("paused by {}", self.actor()));
        self.set_status(
            task,
            TaskStatus::Paused,
            Some(StatusReason::manual(message)),
            "paused",
        )
        .await?;
        Ok(())
    }

    /// Lift the hold on one paused task and restore it. The caller holds the write lock.
    pub(crate) async fn release(&self, task: &mut Task) -> Result<(), TaskError> {
        // A paused row without its memory (written by something other than
        // this service) returns to Planned, from where the readiness rule and
        // a human can place it.
        let info = task.pause.clone();
        let (remembered, reason, phase, custom) = match info {
            Some(i) => (i.from, i.from_reason, i.from_phase, i.from_custom_status),
            None => (TaskStatus::Planned, None, None, None),
        };
        let target = if matches!(remembered, TaskStatus::Assigned | TaskStatus::InProgress)
            && task.assignee.is_none()
        {
            TaskStatus::Ready
        } else {
            remembered
        };
        self.set_status(task, target, reason, "resumed").await?;
        let mut restored = false;
        if task.status == TaskStatus::InProgress && phase.is_some() {
            task.phase = phase;
            restored = true;
        }
        if let Some(custom) = custom
            && let Some(column) = self.board_repo().get_status(custom).await?
            && column.maps_to == task.status
        {
            task.custom_status = Some(custom);
            restored = true;
        }
        if restored {
            self.save_task(task).await?;
        }
        if task.status.is_pre_work() && self.reevaluate(task.id).await?.is_some() {
            *task = self.require_task(task.id).await?;
        }
        Ok(())
    }

    /// The tasks a scope covers, oldest first. Fails if the scope's subject does not exist.
    /// The tasks of a scope an employee asks to pause or resume. Employees
    /// act on single tasks (and their subtasks) only; wider holds are the
    /// owner's. Each task that would change is then checked separately, so a
    /// refusal changes nothing.
    async fn employee_scope(&self, scope: PauseScope) -> Result<Vec<Task>, TaskError> {
        match scope {
            PauseScope::Task(_) => self.tasks_in_scope(scope).await,
            _ => Err(TaskError::NotAuthorised(format!(
                "{} may only pause or resume single tasks, not a whole {}",
                self.actor(),
                scope_kind(scope)
            ))),
        }
    }

    async fn tasks_in_scope(&self, scope: PauseScope) -> Result<Vec<Task>, TaskError> {
        match scope {
            PauseScope::Task(id) => {
                let root = self.require_task(id).await?;
                let mut out = Vec::new();
                let mut queue = vec![root];
                while let Some(task) = queue.pop() {
                    queue.extend(
                        self.tasks()
                            .list(&TaskFilter::default().with_parent(task.id))
                            .await?,
                    );
                    out.push(task);
                }
                out.sort_by(|a, b| a.created_at.cmp(&b.created_at).then(a.id.cmp(&b.id)));
                Ok(out)
            }
            PauseScope::Project(id) => {
                self.require_project(id).await?;
                Ok(self.tasks().list(&TaskFilter::project(id)).await?)
            }
            PauseScope::Department(id) => {
                if self.refs().department_company(id).await?.is_none() {
                    return Err(TaskError::not_found("department", id));
                }
                Ok(self
                    .tasks()
                    .list(&TaskFilter::default().with_department(id))
                    .await?)
            }
            PauseScope::Company(id) => {
                self.require_company(id).await?;
                Ok(self.tasks().list(&TaskFilter::company(id)).await?)
            }
        }
    }
}

fn scope_kind(scope: PauseScope) -> &'static str {
    match scope {
        PauseScope::Task(_) => "task",
        PauseScope::Project(_) => "project",
        PauseScope::Department(_) => "department",
        PauseScope::Company(_) => "company",
    }
}
