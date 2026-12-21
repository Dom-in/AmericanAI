//! Running one action step.

use super::*;
use crate::gate_store::ClaimFor;

impl AutomationService {
    // -- actions ---------------------------------------------------------------------

    pub(super) async fn run_action(
        &self,
        wf: &Workflow,
        run: &mut WorkflowRun,
        step: &Step,
        call: &ActionCall,
        existing: Option<StepRun>,
        claim: &RunClaim,
    ) -> AutomationResult<Flow> {
        let now = self.now();
        let (step_retry, step_timeout) = match &step.kind {
            StepKind::Action {
                retry,
                timeout_secs,
                ..
            } => (retry.as_ref(), *timeout_secs),
            _ => (None, None),
        };
        let retry = step_retry.unwrap_or(&wf.spec.retry);
        let mut record = existing.unwrap_or_else(|| new_step(run, &step.id, now));

        // The engine trying again by itself after a failure, also when that
        // retry first had to wait for the owner's cost approval.
        let auto_retry = match record.status {
            StepStatus::Retrying => true,
            StepStatus::WaitingApproval => {
                record.attempts > 0
                    && record
                        .approval
                        .as_ref()
                        .is_some_and(|a| a.source == ApprovalSource::Cost)
            }
            _ => false,
        };

        // Where are we in this step's life?
        let mut resumed = false;
        match record.status {
            StepStatus::Retrying if record.wake_at.is_some_and(|w| w > now) => {
                return self.suspend(wf, run, &record, RunStatus::Sleeping).await;
            }
            StepStatus::WaitingApproval
                if !record
                    .approval
                    .as_ref()
                    .and_then(|a| a.decision.as_ref())
                    .is_some_and(|d| d.approved) =>
            {
                return self
                    .suspend(wf, run, &record, RunStatus::WaitingApproval)
                    .await;
            }
            StepStatus::Interrupted => resumed = true,
            _ => {}
        }

        let Some(spec) = self.inner.catalog.get(&call.kind) else {
            return self
                .fail(
                    wf,
                    run,
                    record,
                    format!("action '{}' is not registered", call.kind),
                )
                .await;
        };
        let grant = record.approval.as_ref().and_then(|a| {
            a.decision
                .as_ref()
                .filter(|d| d.approved)
                .map(|d| ApprovalGrant {
                    reference: a.reference.clone(),
                    decision: d.clone(),
                })
        });

        // Risk gate and the owner's cost limit: both run in engine code,
        // whatever the definition says. A step that needs both is held once,
        // as a cost approval (the owner's), with both reasons.
        let risk_hold = (grant.is_none()
            && self.inner.config.approval_policy.decide(spec.risk, false)
                != ApprovalDecision::Allow)
            .then(|| {
                format!(
                    "Workflow \"{}\" wants to run {} ({:?} risk): {}",
                    wf.spec.name, spec.kind, spec.risk, spec.description
                )
            });
        let cost_hold = if grant.is_none() && spec.uses_model {
            self.cost_hold(wf, run, auto_retry).await?
        } else {
            None
        };
        let hold = match (cost_hold, risk_hold) {
            (Some(cost), Some(risk)) => Some((ApprovalSource::Cost, format!("{cost} {risk}"))),
            (Some(cost), None) => Some((ApprovalSource::Cost, cost)),
            (None, Some(risk)) => Some((ApprovalSource::Risk, risk)),
            (None, None) => None,
        };
        if let Some((source, prompt)) = hold {
            record.status = StepStatus::WaitingApproval;
            record.approval = Some(ApprovalState {
                source,
                reference: None,
                prompt,
                requested_at: now,
                reminders: 0,
                decision: None,
            });
            return self.hold(wf, run, &record).await;
        }

        let doc = self.context(wf, run).await?;
        let params = match template::render_value(&call.params, &doc) {
            Ok(p) => p,
            Err(e) => return self.fail(wf, run, record, e.to_string()).await,
        };

        // An interrupted attempt is repeated under its original number (and
        // idempotency key); anything else is a new attempt.
        let attempt = if resumed {
            record.attempts.max(1)
        } else {
            record.attempts + 1
        };
        if auto_retry && spec.uses_model {
            // A retry may spend as much as a run, so it needs its own place
            // under the daily caps.
            let what = ClaimFor::Retry {
                step: &step.id,
                attempt,
            };
            if let Some(reason) = self.claim_model_use(wf, run, what).await? {
                let last = record.error.clone().unwrap_or_default();
                let message = format!("{last} (not tried again: {reason})");
                return self.fail(wf, run, record, message).await;
            }
        }
        if !resumed {
            run.attempts += 1;
        }
        record.status = StepStatus::Running;
        record.attempts = attempt;
        record.input = Some(params.clone());
        record.error = None;
        record.wake_at = None;
        run.status = RunStatus::Running;
        run.wake_at = None;
        // BEFORE: the attempt is on record before anything happens.
        if !self.store().save_run_and_step(run, &record).await? {
            return Ok(Flow::Stop);
        }

        let ctx = RunContext {
            run_id: run.id,
            workflow_id: wf.id,
            workflow_version: wf.version,
            workflow_name: wf.spec.name.clone(),
            company: wf.spec.company,
            step_id: step.id.clone(),
            attempt,
            idempotency_key: format!("{}:{}:{}", run.id, step.id, attempt),
            resumed_after_interruption: resumed,
            trigger: run.trigger.clone(),
            unprompted: run.trigger.kind != TriggerKind::Manual,
            approval: grant.clone(),
            check: self.check_output(run).await?,
        };
        let limit = step_timeout
            .map(std::time::Duration::from_secs)
            .unwrap_or(self.inner.config.default_step_timeout);
        let executor = self.inner.executor.clone();
        let rendered = ActionCall {
            kind: call.kind.clone(),
            params,
        };
        // A separate task, so a panicking action fails its step instead of
        // taking the engine down, and so timeout and cancellation can drop it.
        let mut task = tokio::spawn(async move { executor.execute(&rendered, &ctx).await });
        let mut timed_out = false;
        let outcome = tokio::select! {
            joined = tokio::time::timeout(limit, &mut task) => match joined {
                Ok(Ok(outcome)) => outcome,
                Ok(Err(e)) => ActionOutcome::failed(if e.is_panic() { "the action panicked" } else { "the action was aborted" }, false),
                Err(_) => {
                    task.abort();
                    timed_out = true;
                    ActionOutcome::failed(format!("timed out after {} s", limit.as_secs_f64()), true)
                }
            },
            _ = claim.cancel.notified() => {
                task.abort();
                record.status = StepStatus::Failed;
                record.error = Some("cancelled while executing".to_string());
                record.finished_at = Some(self.now());
                self.store().save_step(&record).await?;
                return Ok(Flow::Stop);
            }
        };

        // An action's error is untrusted text that can echo a credential
        // (a provider quoting the key it refused). Redact it once, here,
        // before it reaches the step record, the run, its event and summary.
        let outcome = match outcome {
            ActionOutcome::Failed { message, retryable } => ActionOutcome::Failed {
                message: aai_security::redact(&message),
                retryable,
            },
            other => other,
        };

        // AFTER: record the result and the run's next position together.
        let now = self.now();
        match outcome {
            ActionOutcome::Success { output } => {
                record.output = Some(output);
                self.advance(wf, run, record, StepStatus::Succeeded, step.next.as_deref())
                    .await
            }
            ActionOutcome::NothingToReport => {
                record.status = StepStatus::Succeeded;
                record.output = Some(json!({"nothing_to_report": true}));
                record.finished_at = Some(now);
                self.finish(wf, run, Some(&record), RunStatus::SucceededSilently, None)
                    .await?;
                Ok(Flow::Stop)
            }
            ActionOutcome::Failed { message, .. } if timed_out && !spec.idempotent => {
                // The action may or may not have taken effect. Do not guess.
                let message = format!(
                    "action '{}' {message}; it is not declared idempotent, so it is unknown whether it took effect",
                    spec.kind
                );
                record.status = StepStatus::Interrupted;
                record.error = Some(message.clone());
                run.error = Some(message);
                self.suspend(wf, run, &record, RunStatus::NeedsVerification)
                    .await
            }
            ActionOutcome::Failed { message, retryable }
                if retryable && attempt < retry.max_attempts =>
            {
                let wake = now
                    .checked_add_signed(retry.delay_after(attempt, random_unit()))
                    .unwrap_or_else(|| far_future(now));
                record.status = StepStatus::Retrying;
                record.error = Some(message);
                record.wake_at = Some(wake);
                self.suspend(wf, run, &record, RunStatus::Sleeping).await
            }
            ActionOutcome::Failed { message, .. } => {
                let message = if attempt > 1 {
                    format!("{message} (after {attempt} attempts)")
                } else {
                    message
                };
                self.fail(wf, run, record, message).await
            }
            ActionOutcome::NeedsApproval { .. } if grant.is_some() => {
                self.fail(
                    wf,
                    run,
                    record,
                    format!(
                        "action '{}' asked for approval again after it was approved",
                        spec.kind
                    ),
                )
                .await
            }
            ActionOutcome::NeedsApproval { approval_ref } => {
                record.status = StepStatus::WaitingApproval;
                record.approval = Some(ApprovalState {
                    source: ApprovalSource::Action,
                    reference: Some(approval_ref),
                    prompt: format!(
                        "Workflow \"{}\": {} needs approval",
                        wf.spec.name, spec.kind
                    ),
                    requested_at: now,
                    reminders: 0,
                    decision: None,
                });
                self.hold(wf, run, &record).await
            }
        }
    }
}
