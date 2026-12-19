//! The drive loop, sleeps and approval gates.

use super::*;

impl AutomationService {
    // -- the drive loop --------------------------------------------------------------

    /// Execute a run until it finishes or has to wait. Does nothing when the
    /// run is finished, not yet due, or being driven by another task.
    /// The scheduler calls this; it is public for applications that want to
    /// run something immediately instead of waiting for the next tick.
    pub async fn drive(&self, run_id: WorkflowRunId) -> AutomationResult<()> {
        let Some(claim) = self.claim(run_id) else {
            return Ok(());
        };
        self.drive_claimed(run_id, &claim).await
    }

    pub(super) async fn drive_claimed(
        &self,
        run_id: WorkflowRunId,
        claim: &RunClaim,
    ) -> AutomationResult<()> {
        let mut run = self
            .store()
            .get_run(run_id)
            .await?
            .ok_or_else(|| AutomationError::not_found("workflow run", run_id))?;
        if run.status.is_terminal() {
            return Ok(());
        }
        if run.status == RunStatus::Running {
            // We hold the claim, so nobody is executing it: it was orphaned.
            self.recover_run(&mut run, &mut RecoveryReport::default())
                .await?;
        }
        let wf = self.definition_of(&run).await?;
        let mut gated = false;

        loop {
            if run.status.is_terminal() || run.status == RunStatus::NeedsVerification {
                return Ok(());
            }
            let now = self.now();
            if self.stopped() {
                // Emergency stop: hold the run where it is. It continues from
                // the same step once the stop is released.
                if run.status == RunStatus::Running {
                    run.status = RunStatus::Queued;
                    self.store().save_run(&run).await?;
                }
                return Ok(());
            }
            if deadline(&wf, &run).is_some_and(|d| d <= now) {
                let message = format!(
                    "run exceeded its time limit of {} s",
                    wf.spec.run_timeout_secs.unwrap_or_default()
                );
                self.finish(&wf, &mut run, None, RunStatus::Failed, Some(message))
                    .await?;
                return Ok(());
            }
            let waiting = matches!(
                run.status,
                RunStatus::Sleeping | RunStatus::WaitingEvent | RunStatus::WaitingApproval
            );
            if waiting && run.wake_at.is_none_or(|w| w > now) {
                return Ok(());
            }
            if run.status == RunStatus::Queued {
                // `queue` concurrency: wait for earlier runs. Checked and
                // claimed under the admission lock so two queued runs of the
                // same workflow cannot both start.
                let _admission = self.inner.admission.lock().await;
                if wf.spec.concurrency == ConcurrencyPolicy::Queue
                    && self.store().has_run_ahead(wf.id, &run).await?
                {
                    return Ok(());
                }
                run.status = RunStatus::Running;
                run.started_at.get_or_insert(now);
                if !self.store().save_run(&run).await? {
                    return Ok(());
                }
            }
            if !gated {
                // Pre-check and model-run caps, before the first step only.
                gated = true;
                if let crate::service::gate::Gate::Stopped = self.gate(&wf, &mut run, claim).await?
                {
                    return Ok(());
                }
            }
            let Some(step_id) = run.current_step.clone() else {
                self.finish(&wf, &mut run, None, RunStatus::Succeeded, None)
                    .await?;
                return Ok(());
            };
            let Some(step) = wf.spec.step(&step_id) else {
                let message = format!("step '{step_id}' is not part of the definition");
                self.finish(&wf, &mut run, None, RunStatus::Failed, Some(message))
                    .await?;
                return Ok(());
            };
            let existing = self.store().get_step(run.id, &step_id).await?;
            let flow = match &step.kind {
                StepKind::Action { action, .. } => {
                    self.run_action(&wf, &mut run, step, action, existing, claim)
                        .await?
                }
                StepKind::Branch {
                    condition,
                    then,
                    otherwise,
                } => {
                    let mut record = existing.unwrap_or_else(|| new_step(&mut run, &step_id, now));
                    record.attempts = 1;
                    record.input = Some(json!({"condition": condition.source()}));
                    let doc = self.context(&wf, &run).await?;
                    match condition.eval(&doc) {
                        Ok(result) => {
                            record.output = Some(json!({"result": result}));
                            let next = if result {
                                then.as_deref()
                            } else {
                                otherwise.as_deref()
                            };
                            self.advance(&wf, &mut run, record, StepStatus::Succeeded, next)
                                .await?
                        }
                        Err(e) => {
                            self.fail(
                                &wf,
                                &mut run,
                                record,
                                format!("condition could not be evaluated: {e}"),
                            )
                            .await?
                        }
                    }
                }
                StepKind::Delay { seconds } => {
                    let until = after_secs(now, *seconds);
                    self.run_sleep(&wf, &mut run, step, existing, until, now)
                        .await?
                }
                StepKind::WaitUntil { at } => {
                    let doc = self.context(&wf, &run).await?;
                    let parsed = template::render_str(at, &doc)
                        .map_err(|e| e.to_string())
                        .and_then(|v| match v {
                            Value::String(s) => DateTime::parse_from_rfc3339(s.trim())
                                .map(|t| t.with_timezone(&Utc))
                                .map_err(|e| format!("'{s}' is not an RFC 3339 timestamp: {e}")),
                            other => {
                                Err(format!("wait_until needs a timestamp string, got {other}"))
                            }
                        });
                    match parsed {
                        Ok(until) => {
                            self.run_sleep(&wf, &mut run, step, existing, until, now)
                                .await?
                        }
                        Err(message) => {
                            let record =
                                existing.unwrap_or_else(|| new_step(&mut run, &step_id, now));
                            self.fail(&wf, &mut run, record, message).await?
                        }
                    }
                }
                StepKind::WaitForEvent { .. } => {
                    self.run_wait_for_event(&wf, &mut run, step, existing, now)
                        .await?
                }
                StepKind::Approval {
                    prompt,
                    timeout_secs,
                    on_reject,
                } => {
                    self.run_gate(
                        &wf,
                        &mut run,
                        step,
                        existing,
                        prompt,
                        *timeout_secs,
                        on_reject.as_deref(),
                        now,
                    )
                    .await?
                }
                StepKind::Stop { outcome, message } => {
                    let mut record = existing.unwrap_or_else(|| new_step(&mut run, &step_id, now));
                    record.attempts = 1;
                    record.status = StepStatus::Succeeded;
                    record.finished_at = Some(now);
                    let (status, error) = match outcome {
                        StopOutcome::Success => (RunStatus::Succeeded, None),
                        StopOutcome::Silent => (RunStatus::SucceededSilently, None),
                        StopOutcome::Failure => (
                            RunStatus::Failed,
                            Some(if message.is_empty() {
                                "stopped by a stop step".to_string()
                            } else {
                                message.clone()
                            }),
                        ),
                    };
                    self.finish(&wf, &mut run, Some(&record), status, error)
                        .await?;
                    Flow::Stop
                }
            };
            if matches!(flow, Flow::Stop) {
                return Ok(());
            }
        }
    }

    /// Delay and wait-until: sleep until `until`, durably.
    pub(super) async fn run_sleep(
        &self,
        wf: &Workflow,
        run: &mut WorkflowRun,
        step: &Step,
        existing: Option<StepRun>,
        until: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> AutomationResult<Flow> {
        let mut record = match existing {
            // Already sleeping: the wake time fixed on first entry stands.
            Some(r) if r.status == StepStatus::Sleeping => r,
            Some(r) => r,
            None => {
                let mut r = new_step(run, &step.id, now);
                r.attempts = 1;
                r.wake_at = Some(until);
                r.input = Some(json!({"until": until}));
                r
            }
        };
        let wake = record.wake_at.unwrap_or(until);
        if wake <= now {
            record.output = Some(json!({"woke_at": now}));
            return self
                .advance(wf, run, record, StepStatus::Succeeded, step.next.as_deref())
                .await;
        }
        record.status = StepStatus::Sleeping;
        record.wake_at = Some(wake);
        self.suspend(wf, run, &record, RunStatus::Sleeping).await
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn run_gate(
        &self,
        wf: &Workflow,
        run: &mut WorkflowRun,
        step: &Step,
        existing: Option<StepRun>,
        prompt: &str,
        timeout_secs: Option<u64>,
        on_reject: Option<&str>,
        now: DateTime<Utc>,
    ) -> AutomationResult<Flow> {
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
            record.wake_at = timeout_secs.map(|s| after_secs(now, s));
            record.approval = Some(ApprovalState {
                source: ApprovalSource::Gate,
                reference: None,
                prompt: rendered,
                requested_at: now,
                decision: None,
            });
            return self
                .suspend(wf, run, &record, RunStatus::WaitingApproval)
                .await;
        };
        if record.status == StepStatus::WaitingApproval && record.wake_at.is_some_and(|w| w <= now)
        {
            record.error = Some("nobody decided before the approval timed out".to_string());
            return match on_reject {
                Some(target) => {
                    self.advance(wf, run, record, StepStatus::TimedOut, Some(target))
                        .await
                }
                None => {
                    let mut record = record;
                    record.status = StepStatus::TimedOut;
                    record.finished_at = Some(now);
                    record.wake_at = None;
                    self.finish(
                        wf,
                        run,
                        Some(&record),
                        RunStatus::Failed,
                        Some("approval timed out".to_string()),
                    )
                    .await?;
                    Ok(Flow::Stop)
                }
            };
        }
        // Still undecided and not timed out: keep waiting.
        self.suspend(wf, run, &record, RunStatus::WaitingApproval)
            .await
    }
}
