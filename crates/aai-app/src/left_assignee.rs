//! A task whose employee is retired or suspended does not start.
//!
//! [`AppCore::start_task_work`] is the one way work starts (a button, a
//! waiting or interrupted run, a decided approval, an automation, a timer, a
//! chat message, an employee staffed on an outside agent), so the check there
//! covers all of them. Nothing about the task changes: it keeps its status,
//! its employee and its history until the owner gives it to someone else or
//! brings the employee back.

use crate::AppCore;
use aai_core::id::EmployeeId;
use aai_core::{CoreError, CoreResult};
use aai_org::{Employee, EmploymentStatus};
use aai_runtime::{AgentStatus, Run};
use aai_tasks::Task;
use aai_tools::{ApprovalId, ApprovalRequest, ApprovalStatus};
use aai_workforce::LaunchWait;
use serde::Serialize;

/// Why the employee of a task cannot work on it. The strings are stable:
/// screens depend on them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum LeftAssignee {
    #[serde(rename = "task_employee_retired")]
    Retired,
    #[serde(rename = "task_employee_suspended")]
    Suspended,
}

impl LeftAssignee {
    pub fn of(e: &Employee) -> Option<Self> {
        match e.status {
            EmploymentStatus::Retired => Some(Self::Retired),
            EmploymentStatus::Suspended => Some(Self::Suspended),
            _ => None,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Retired => "task_employee_retired",
            Self::Suspended => "task_employee_suspended",
        }
    }

    fn word(self) -> &'static str {
        match self {
            Self::Retired => "retired",
            Self::Suspended => "suspended",
        }
    }

    /// The refusal. The desktop app recognises this sentence
    /// (`lib/backendText.ts`) wherever a reason is shown.
    fn refusal(self, name: &str) -> CoreError {
        CoreError::Conflict(format!(
            "{name} is {} and cannot start work; assign someone else or bring them back",
            self.word()
        ))
    }
}

impl AppCore {
    /// `Err(Conflict)` when `assignee` is retired or suspended.
    pub(crate) async fn refuse_left_assignee(&self, assignee: EmployeeId) -> CoreResult<()> {
        let e = self.org.get_employee(assignee).await?;
        match LeftAssignee::of(&e) {
            Some(left) => {
                tracing::info!(employee = %assignee, code = left.code(), "work was not started");
                Err(left.refusal(&e.name))
            }
            None => Ok(()),
        }
    }

    /// `Err(Conflict)` when the employee who asked for a held action is
    /// retired or suspended: they may use no tool, so once approved it could
    /// never run. Checked before anything is decided; it can still be denied.
    pub(crate) async fn refuse_left_requester(&self, request: &ApprovalRequest) -> CoreResult<()> {
        let e = self.org.get_employee(request.employee_id).await?;
        match LeftAssignee::of(&e) {
            // The desktop app recognises this sentence too.
            Some(left) if request.status == ApprovalStatus::Pending => {
                Err(CoreError::Conflict(format!(
                    "{} is {}, so this action cannot run; deny it",
                    e.name,
                    left.word()
                )))
            }
            _ => Ok(()),
        }
    }

    /// The action `run` waits for was approved, but its employee left before
    /// it ran. Whether it was taken back, so that it can never run.
    async fn withdraw_approval_left_behind(
        &self,
        run: &Run,
        employee: &Employee,
        left: LeftAssignee,
    ) -> CoreResult<bool> {
        let Some(id) = run
            .state
            .awaiting_approval
            .as_ref()
            .and_then(|a| a.approval_id.parse::<ApprovalId>().ok())
        else {
            return Ok(false);
        };
        let why = format!("never run: {} is {}", employee.name, left.word());
        let taken_back = self.tools.approvals().withdraw_unrun(id, &why).await?;
        if taken_back {
            tracing::info!(approval = %id, run = %run.id, code = left.code(), "an approved action that never ran was taken back");
        }
        Ok(taken_back)
    }

    /// Close the unfinished run a retired or suspended employee left on a
    /// task that now belongs to someone else, so that the new employee can
    /// start their own. The run stays in the task's history. Refused while it
    /// waits for a decision: the owner decides on that first. An action that
    /// was approved but never ran is over with it.
    ///
    /// Call it only as the task's registered worker: nothing else drives the
    /// run then.
    pub(crate) async fn close_run_left_behind(&self, task: &Task) -> CoreResult<()> {
        let Some(mut run) = self.dispatcher.open_run(task.id).await? else {
            return Ok(());
        };
        if task.assignee.is_none_or(|a| a == run.employee_id) || self.engine.is_executing(run.id) {
            return Ok(());
        }
        let before = self.org.get_employee(run.employee_id).await?;
        let Some(left) = LeftAssignee::of(&before) else {
            return Ok(());
        };
        if run.status == AgentStatus::WaitingForApproval
            && self.dispatcher.launch_wait(&run).await? == LaunchWait::Unanswered
            && !self
                .withdraw_approval_left_behind(&run, &before, left)
                .await?
        {
            return Err(CoreError::Conflict(
                "an action waits for your decision".into(),
            ));
        }
        run.status = AgentStatus::Failed;
        run.state.status_reason = Some(format!(
            "{} is {}; the task went to someone else",
            before.name,
            left.word()
        ));
        Ok(self.engine.store().save(&mut run).await?)
    }
}
