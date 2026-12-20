//! Holding a run for a person's decision and saying so.

use super::*;

impl AutomationService {
    /// Hold the run at `step` until a person decides. The announcement is a
    /// hint for the notification layer; the stored run is the record.
    pub(super) async fn hold(
        &self,
        wf: &Workflow,
        run: &mut WorkflowRun,
        step: &StepRun,
    ) -> AutomationResult<Flow> {
        run.status = RunStatus::WaitingApproval;
        run.wake_at = wake_time(wf, run, step.wake_at);
        // Not saved means the run was cancelled meanwhile: nothing to decide.
        if self.store().save_run_and_step(run, step).await?
            && let Some(approval) = &step.approval
        {
            self.announce_held(wf, run, &step.step_id, approval);
        }
        Ok(Flow::Stop)
    }

    fn announce_held(
        &self,
        wf: &Workflow,
        run: &WorkflowRun,
        step_id: &str,
        approval: &ApprovalState,
    ) {
        let name = &wf.spec.name;
        self.emit(
            EventKind::WorkflowNeedsApproval,
            format!("Workflow \"{name}\" is waiting for a decision"),
            json!({
                "workflow_id": run.workflow_id,
                "workflow_name": name,
                "workflow_version": run.workflow_version,
                "workflow_run_id": run.id,
                "company_id": run.company,
                "step_id": step_id,
                "source": approval.source,
                "prompt": approval.prompt,
            }),
        );
    }
}
