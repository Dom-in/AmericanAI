//! Startup recovery and run listings.

use super::*;

impl Engine {
    /// Call once at startup. Every run that was mid-execution when the process
    /// stopped is reconciled: unfinished tool calls are marked uncertain and a
    /// handover report is written. The runs are returned so the application
    /// can resume them with `run`.
    pub async fn recover_interrupted(&self) -> Result<Vec<Run>, RuntimeError> {
        let mut out = Vec::new();
        for mut run in self.store.list_by_statuses(ACTIVE).await? {
            self.reconcile_interrupted(&mut run).await?;
            out.push(run);
        }
        Ok(out)
    }

    /// Runs that are waiting for a model and may be retried now.
    pub async fn waiting_for_resources(&self) -> Result<Vec<Run>, RuntimeError> {
        self.store
            .list_by_statuses(&[AgentStatus::WaitingForResources])
            .await
    }

    /// Runs holding a tool call for a person's decision.
    pub async fn waiting_for_approval(&self) -> Result<Vec<Run>, RuntimeError> {
        self.store
            .list_by_statuses(&[AgentStatus::WaitingForApproval])
            .await
    }

    /// Whether an activation of this run is executing in this process now.
    pub fn is_executing(&self, id: RunId) -> bool {
        self.executing
            .lock()
            .map(|s| s.contains(&id))
            .unwrap_or(false)
    }

    // ---- internals ------------------------------------------------------

    pub(super) async fn reconcile_interrupted(&self, run: &mut Run) -> Result<(), RuntimeError> {
        let uncertain = self.store.mark_started_uncertain(run.id).await?;
        run.status = AgentStatus::Recovering;
        run.state.status_reason = Some("interrupted; resuming from the last checkpoint".into());
        run.state.stop_cause = None;
        let mut act = Activation::default();
        self.write_handover(run, HandoverReason::Interrupted, &mut act)
            .await?;
        self.store.save(run).await?;
        self.publish(
            EventKind::AgentRecovered,
            format!(
                "{} was interrupted and is ready to resume from its last checkpoint",
                run.state.identity.name
            ),
            run,
            json!({"uncertain_operations": uncertain, "steps": run.state.steps}),
        );
        Ok(())
    }
}

pub(super) const ACTIVE: &[AgentStatus] = &[
    AgentStatus::Planning,
    AgentStatus::Researching,
    AgentStatus::Working,
    AgentStatus::Coding,
    AgentStatus::Testing,
    AgentStatus::Reviewing,
    AgentStatus::SwitchingModel,
    // A crash after recovery but before the next step leaves a run here.
    AgentStatus::Recovering,
];
