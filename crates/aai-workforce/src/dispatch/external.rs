//! The dispatcher's path for employees staffed on an external agent CLI
//! (see [`crate::external`]). The run record is updated here instead of by
//! the engine; the task's status follows it as for any run, except that a
//! finished external run always goes to review.

use super::{Dispatcher, WorkOutcome};
use crate::external::{ExternalOutcome, LaunchWait};
use aai_core::{CoreError, CoreResult};
use aai_runtime::{AgentStatus, Run, StopCause};
use aai_tasks::{FailureCategory, FailureInfo, Task, TaskResult, TaskStatus, Transition};

impl Dispatcher {
    /// The external agent `employee` is staffed on, when external work is
    /// connected and they are.
    pub(super) async fn external_agent(
        &self,
        employee: aai_core::id::EmployeeId,
    ) -> CoreResult<Option<String>> {
        match &self.external {
            Some(x) => x.staffed_on(employee).await,
            None => Ok(None),
        }
    }

    /// Whether a run waiting for approval may continue by itself: a person
    /// answered. Never true because no question was found.
    pub async fn approval_decided(&self, run: &Run) -> CoreResult<bool> {
        Ok(self.launch_wait(run).await? == LaunchWait::Answered)
    }

    /// Where the question stands that a run waiting for approval waits for:
    /// for an external run its launch, otherwise the tool call it holds.
    pub async fn launch_wait(&self, run: &Run) -> CoreResult<LaunchWait> {
        if run.status == AgentStatus::WaitingForApproval
            && run.state.awaiting_approval.is_none()
            && let (Some(x), Some(task)) = (&self.external, run.task_id)
            && x.staffed_on(run.employee_id).await?.is_some()
        {
            let task = self.tasks.get_task(task).await?;
            return x.launch_wait(&task).await;
        }
        Ok(match self.engine.approval_decided(run).await? {
            true => LaunchWait::Answered,
            false => LaunchWait::Unanswered,
        })
    }

    pub(super) async fn work_external(
        &self,
        task: Task,
        mut run: Run,
        agent: &str,
        resumed: bool,
    ) -> CoreResult<WorkOutcome> {
        let Some(x) = self.external.clone() else {
            return Err(CoreError::Internal("external work is not connected".into()));
        };
        // Still waiting for the owner to approve the launch: nothing to do.
        if run.status == AgentStatus::WaitingForApproval
            && x.launch_wait(&task).await? == LaunchWait::Unanswered
        {
            let task = if task.status == TaskStatus::Waiting {
                task
            } else {
                self.settle_external(task.id, &run, agent).await?
            };
            return Ok(WorkOutcome {
                task,
                run,
                model_switches: 0,
                resumed: true,
            });
        }

        let before = task.status;
        if before != TaskStatus::InProgress {
            self.tasks
                .transition(task.id, Transition::to(TaskStatus::InProgress))
                .await?;
        }
        run.status = AgentStatus::Working;
        run.state.status_reason = None;
        run.state.stop_cause = None;
        run.state.retry_at = None;
        if let Err(e) = self.engine.store().save(&mut run).await {
            let e = CoreError::from(e);
            self.revert(task.id, before, &e).await;
            return Err(e);
        }

        // A CLI takes no input mid-run: owner notes waiting for the task go
        // into its prompt now, and count as read only if it actually ran.
        let notes = self.engine.store().queued_notes(&run).await?;
        let mut briefed = run.clone();
        for n in &notes {
            briefed.objective.push_str("\n\n");
            briefed
                .objective
                .push_str(&aai_runtime::note_message_text(n));
        }
        let outcome = match x.work(&task, &briefed, agent).await {
            Ok(o) => o,
            Err(e) => {
                // The launch itself broke: this run is over, the task goes back.
                run.status = AgentStatus::Failed;
                run.state.status_reason = Some(format!("{agent} could not be run: {e}"));
                if let Err(save) = self.engine.store().save(&mut run).await {
                    tracing::error!(run = %run.id, error = %save, "could not record a failed external run");
                }
                self.revert(task.id, before, &e).await;
                return Err(e);
            }
        };
        if matches!(outcome, ExternalOutcome::Finished { .. }) && !notes.is_empty() {
            self.engine.deliver_these_notes(&run, notes).await?;
        }
        apply(&mut run, outcome);
        self.engine.store().save(&mut run).await?;
        let task = self.settle_external(task.id, &run, agent).await?;
        Ok(WorkOutcome {
            task,
            run,
            model_switches: 0,
            resumed,
        })
    }

    async fn settle_external(
        &self,
        task_id: aai_core::id::TaskId,
        run: &Run,
        agent: &str,
    ) -> CoreResult<Task> {
        let reason = run.state.status_reason.clone().unwrap_or_default();
        match run.status {
            AgentStatus::Completed => {
                let task = self.tasks.get_task(task_id).await?;
                let result = TaskResult {
                    summary: run.state.result.clone().unwrap_or_default(),
                    ..task.result.clone().unwrap_or_default()
                };
                self.tasks.record_result(task_id, result).await?;
                // An external agent's report is untrusted and its changes are
                // unmerged: a person or a reviewer checks them.
                let t = Transition::to(TaskStatus::Reviewing)
                    .with_reason(format!("{agent} finished; its changes await review"));
                Ok(self.tasks.transition(task_id, t).await?.task)
            }
            AgentStatus::Failed => {
                let info = FailureInfo {
                    category: FailureCategory::Tool,
                    message: reason,
                };
                Ok(self.tasks.fail(task_id, info).await?.task)
            }
            AgentStatus::Blocked => self.hold(task_id, TaskStatus::Blocked, reason).await,
            AgentStatus::WaitingForApproval | AgentStatus::WaitingForResources => {
                self.hold(task_id, TaskStatus::Waiting, reason).await
            }
            AgentStatus::Paused => {
                self.hold(task_id, TaskStatus::Waiting, format!("Paused: {reason}"))
                    .await
            }
            other => Err(CoreError::Internal(format!(
                "external run ended in unexpected status {other:?}"
            ))),
        }
    }
}

/// Record how the launch ended on the run.
fn apply(run: &mut Run, outcome: ExternalOutcome) {
    match outcome {
        ExternalOutcome::Finished {
            summary,
            success: true,
            notice,
        } => {
            run.status = AgentStatus::Completed;
            run.state.result = Some(summary);
            if let Some(n) = notice {
                run.state.stop_cause = Some(n.cause);
                run.state.status_reason = Some(n.detail).filter(|d| !d.is_empty());
            }
        }
        ExternalOutcome::Finished {
            summary,
            success: false,
            ..
        } => {
            run.status = AgentStatus::Failed;
            run.state.status_reason = Some(summary);
        }
        ExternalOutcome::NeedsApproval { reason } => {
            run.status = AgentStatus::WaitingForApproval;
            run.state.awaiting_approval = None;
            run.state.status_reason = Some(reason);
        }
        ExternalOutcome::Later { reason, retry_at } => {
            run.status = AgentStatus::WaitingForResources;
            run.state.status_reason = Some(reason);
            run.state.retry_at = retry_at;
        }
        ExternalOutcome::Denied { reason } => {
            run.status = AgentStatus::Blocked;
            run.state.status_reason = Some(reason);
            run.state.stop_cause = Some(StopCause::LaunchRefused);
        }
        ExternalOutcome::OverBudget {
            reason,
            retry_at,
            unchecked,
        } => {
            // Recorded as the budget gate records a stopped model call, so
            // every screen says it the same way.
            let code = if unchecked {
                crate::BUDGET_CHECK_FAILED
            } else {
                crate::BUDGET_BLOCKED
            };
            run.status = AgentStatus::WaitingForResources;
            run.state.status_reason = Some(reason);
            run.state.retry_at = retry_at;
            run.state.stop_cause = Some(StopCause::Model { code: code.into() });
        }
        ExternalOutcome::NoRunLimit { reason } => {
            run.status = AgentStatus::Blocked;
            run.state.status_reason = Some(reason);
            run.state.stop_cause = Some(StopCause::NoRunLimit);
        }
        ExternalOutcome::Stopped { reason } => {
            run.status = AgentStatus::Paused;
            run.state.status_reason = Some(reason);
        }
        ExternalOutcome::NoWorkPlace { reason, cause }
        | ExternalOutcome::Held { reason, cause } => {
            run.status = AgentStatus::Blocked;
            run.state.status_reason = Some(reason);
            run.state.stop_cause = Some(cause);
        }
    }
}
