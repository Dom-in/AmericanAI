//! Calls held for a person's approval: waiting, deciding and resuming.

use super::*;
use crate::QUESTION_HOLD_PREFIX;

impl Engine {
    /// Whether calling `run` would make progress on a run held for approval:
    /// true unless its held call is still undecided. Always true for a run
    /// that is not holding a call.
    pub async fn approval_decided(&self, run: &Run) -> Result<bool, RuntimeError> {
        if run.status != AgentStatus::WaitingForApproval {
            return Ok(true);
        }
        let Some(awaited) = &run.state.awaiting_approval else {
            return Ok(true);
        };
        if self
            .store
            .held_execution(run.id, &awaited.approval_id)
            .await?
            .is_none()
        {
            return Ok(true);
        }
        Ok(self
            .tools
            .approval_resolution(run, &awaited.approval_id)
            .await
            .is_some())
    }

    /// Apply a person's decision on a call the run holds for approval.
    ///
    /// `Approved` carries the real output of the approved call, which the
    /// approval layer has run exactly once; `Rejected` tells the model the call
    /// was refused and why. The decision is recorded against the held call's
    /// execution record, so it is safe while an activation of the run is in
    /// flight, and is applied at most once. Nothing runs here: call
    /// [`Engine::run`] afterwards (directly or through the dispatcher) and the
    /// run continues from exactly that call, the model receiving the decision
    /// as that call's result.
    ///
    /// Fails with `NotAwaitingApproval` when the run holds no undecided call
    /// for this approval (never held, already resolved, or the run ended).
    pub async fn resolve_approval(
        &self,
        run_id: RunId,
        approval_id: &str,
        decision: ApprovalResolution,
    ) -> Result<(), RuntimeError> {
        let not_awaiting = || RuntimeError::NotAwaitingApproval {
            run: run_id,
            approval: approval_id.to_string(),
        };
        let run = self.store.get(run_id).await?;
        if run.status.is_terminal() {
            return Err(not_awaiting());
        }
        let held = self
            .store
            .held_execution(run_id, approval_id)
            .await?
            .ok_or_else(not_awaiting)?;
        let (approved, outcome) = match decision {
            ApprovalResolution::Approved { .. } => (true, "approved"),
            ApprovalResolution::Rejected { .. } => (false, "rejected"),
            ApprovalResolution::Answered { .. } => (false, "answered"),
        };
        let out = decision.into_output(&held.tool);
        if !self
            .store
            .resolve_held_execution(run_id, &held.call_id, exec_status(&out), &out)
            .await?
        {
            return Err(not_awaiting());
        }
        self.publish(
            EventKind::AgentStatusChanged,
            format!("{}'s held `{}` call was {}", run.state.identity.name, held.tool, outcome),
            &run,
            json!({"status": run.status, "approval_id": approval_id, "call_id": held.call_id, "approved": approved}),
        );
        Ok(())
    }

    /// Stop the run until a person decides on the held call, or answers the
    /// question it asked (`held` is then the question).
    pub(super) async fn await_approval(
        &self,
        run: &mut Run,
        call_id: &str,
        tool: &str,
        approval_id: String,
        held: &str,
    ) -> Result<(), RuntimeError> {
        let reason = if approval_id.starts_with(QUESTION_HOLD_PREFIX) {
            format!("waiting for your answer: {held}")
        } else {
            format!("waiting for a person to approve `{tool}` (approval {approval_id})")
        };
        run.state.awaiting_approval = Some(AwaitedApproval {
            approval_id,
            call_id: call_id.to_string(),
            tool: tool.to_string(),
            since: aai_core::now(),
        });
        self.set_status(run, AgentStatus::WaitingForApproval, Some(reason))
            .await
    }

    /// The outcome of a call that was held for approval, once decided. `None`:
    /// still undecided, and the run now waits for it.
    pub(super) async fn decided_output(
        &self,
        run: &mut Run,
        call_id: &str,
        name: &str,
        held: Option<ToolOutput>,
    ) -> Result<Option<ToolOutput>, RuntimeError> {
        let (text, approval_id) = held
            .map(|o| (o.content, o.held_for_approval.unwrap_or_default()))
            .unwrap_or_default();
        let Some(decision) = self.tools.approval_resolution(run, &approval_id).await else {
            self.await_approval(run, call_id, name, approval_id, &text)
                .await?;
            return Ok(None);
        };
        let out = decision.into_output(name);
        if self
            .store
            .resolve_held_execution(run.id, call_id, exec_status(&out), &out)
            .await?
        {
            return Ok(Some(out));
        }
        // `resolve_approval` recorded the decision first: its outcome stands.
        match self.store.execution(run.id, call_id).await? {
            Some(ToolExecution {
                status: ExecutionStatus::Succeeded | ExecutionStatus::Failed,
                result: Some(recorded),
                ..
            }) => Ok(Some(recorded)),
            _ => Ok(Some(out)),
        }
    }
}
