//! Approval steps: holding a run for a person's decision, saying so, and
//! what happens when nobody answers. Nothing here approves anything.

use super::*;

impl AutomationService {
    pub(super) async fn run_gate(
        &self,
        wf: &Workflow,
        run: &mut WorkflowRun,
        step: &Step,
        existing: Option<StepRun>,
        now: DateTime<Utc>,
    ) -> AutomationResult<Flow> {
        let StepKind::Approval {
            prompt,
            timeout_secs,
            if_unanswered,
            on_reject,
        } = &step.kind
        else {
            return Err(AutomationError::Corrupt(format!(
                "step {} is not an approval step",
                step.id
            )));
        };
        let wake_at = timeout_secs.map(|s| after_secs(now, s));
        let Some(mut record) = existing else {
            let mut record = new_step(run, &step.id, now);
            record.attempts = 1;
            let doc = self.context(wf, run).await?;
            let rendered = match template::render_str(prompt, &doc) {
                Ok(Value::String(s)) => s,
                Ok(other) => other.to_string(),
                Err(e) => return self.fail(wf, run, record, e.to_string()).await,
            };
            record.status = StepStatus::WaitingApproval;
            record.wake_at = wake_at;
            record.approval = Some(ApprovalState {
                source: ApprovalSource::Gate,
                reference: None,
                prompt: rendered,
                requested_at: now,
                reminders: 0,
                decision: None,
            });
            return self.hold(wf, run, &record).await;
        };
        let due = record.status == StepStatus::WaitingApproval
            && record.wake_at.is_some_and(|w| w <= now);
        if !due {
            // Still undecided and not timed out: keep waiting.
            return self
                .suspend(wf, run, &record, RunStatus::WaitingApproval)
                .await;
        }
        if *if_unanswered == IfUnanswered::Remind {
            // One reminder however long the app was closed; the next is a
            // full interval from now.
            record.wake_at = wake_at;
            if let Some(approval) = record.approval.as_mut() {
                approval.reminders = approval.reminders.saturating_add(1);
            }
            return self.hold(wf, run, &record).await;
        }
        record.error = Some("nobody decided before the approval timed out".to_string());
        match on_reject.as_deref() {
            Some(target) => {
                self.advance(wf, run, record, StepStatus::TimedOut, Some(target))
                    .await
            }
            None => {
                record.status = StepStatus::TimedOut;
                record.finished_at = Some(now);
                record.wake_at = None;
                let message = Some("approval timed out".to_string());
                self.finish(wf, run, Some(&record), RunStatus::Failed, message)
                    .await?;
                Ok(Flow::Stop)
            }
        }
    }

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
                "reminders": approval.reminders,
            }),
        );
    }
}
