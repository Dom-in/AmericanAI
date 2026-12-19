//! Cancellation, approval decisions, verification and crash recovery.

use super::*;

impl AutomationService {
    // -- cancellation ----------------------------------------------------------

    /// Cancel an unfinished run. An action that is executing right now is
    /// abandoned (its future is dropped); what it already did is not undone.
    pub async fn cancel_run(
        &self,
        id: WorkflowRunId,
        reason: &str,
    ) -> AutomationResult<WorkflowRun> {
        let now = self.now();
        if !self.store().cancel_run(id, reason, now).await? {
            return match self.store().get_run(id).await? {
                Some(run) => Err(AutomationError::Conflict(format!(
                    "run {id} already finished ({})",
                    run.status.as_str()
                ))),
                None => Err(AutomationError::not_found("workflow run", id)),
            };
        }
        self.signal_cancel(id);
        let run = self
            .store()
            .get_run(id)
            .await?
            .ok_or_else(|| AutomationError::not_found("workflow run", id))?;
        let name = self
            .store()
            .get_version(run.workflow_id, run.workflow_version)
            .await?
            .map(|w| w.spec.name)
            .unwrap_or_default();
        self.announce_finished(&name, &run, None);
        self.inner.wake.notify_one();
        Ok(run)
    }

    // -- approvals ---------------------------------------------------------------

    /// Approve the approval a run is waiting on. The run continues on the next tick.
    pub async fn approve(
        &self,
        run: WorkflowRunId,
        by: &str,
        note: Option<String>,
    ) -> AutomationResult<WorkflowRun> {
        self.decide(run, true, by, note).await
    }

    /// Reject the approval a run is waiting on. The run continues at the
    /// step's `on_reject` when it has one; otherwise it is cancelled.
    pub async fn reject(
        &self,
        run: WorkflowRunId,
        by: &str,
        note: Option<String>,
    ) -> AutomationResult<WorkflowRun> {
        self.decide(run, false, by, note).await
    }

    pub(super) async fn decide(
        &self,
        run_id: WorkflowRunId,
        approved: bool,
        by: &str,
        note: Option<String>,
    ) -> AutomationResult<WorkflowRun> {
        let _claim = self
            .claim(run_id)
            .ok_or_else(|| AutomationError::Conflict(format!("run {run_id} is busy; try again")))?;
        let mut run = self
            .store()
            .get_run(run_id)
            .await?
            .ok_or_else(|| AutomationError::not_found("workflow run", run_id))?;
        if run.status != RunStatus::WaitingApproval {
            return Err(AutomationError::Conflict(format!(
                "run {run_id} is not waiting for approval (it is {})",
                run.status.as_str()
            )));
        }
        let wf = self.definition_of(&run).await?;
        let step_id = run.current_step.clone().ok_or_else(|| {
            AutomationError::Corrupt(format!("run {run_id} waits for approval without a step"))
        })?;
        let mut step = self
            .store()
            .get_step(run_id, &step_id)
            .await?
            .ok_or_else(|| {
                AutomationError::Corrupt(format!("run {run_id}: no record for step {step_id}"))
            })?;
        let def = wf.spec.step(&step_id).ok_or_else(|| {
            AutomationError::Corrupt(format!(
                "run {run_id}: step {step_id} is not in the definition"
            ))
        })?;
        let Some(approval) = step.approval.as_mut().filter(|a| a.decision.is_none()) else {
            return Err(AutomationError::Conflict(format!(
                "run {run_id} has no undecided approval"
            )));
        };
        let now = self.now();
        approval.decision = Some(ApprovalDecisionRecord {
            approved,
            by: by.to_string(),
            note: note.clone(),
            at: now,
        });
        let is_gate = approval.source == ApprovalSource::Gate;

        run.wake_at = None;
        step.wake_at = None;
        match (is_gate, approved) {
            // A granted gate is a finished step; move on.
            (true, true) => {
                step.status = StepStatus::Succeeded;
                step.output = Some(json!({"approved": true, "by": by, "note": note}));
                step.finished_at = Some(now);
                run.status = RunStatus::Queued;
                run.current_step = def.next.clone();
                self.store().save_run_and_step(&run, &step).await?;
            }
            // A granted action approval: the action itself still has to run.
            (false, true) => {
                run.status = RunStatus::Queued;
                self.store().save_run_and_step(&run, &step).await?;
            }
            (_, false) => {
                step.status = StepStatus::Rejected;
                step.output = Some(json!({"approved": false, "by": by, "note": note}));
                step.finished_at = Some(now);
                let on_reject = match &def.kind {
                    StepKind::Approval { on_reject, .. } => on_reject.clone(),
                    _ => None,
                };
                match on_reject {
                    Some(target) => {
                        run.status = RunStatus::Queued;
                        run.current_step = Some(target);
                        self.store().save_run_and_step(&run, &step).await?;
                    }
                    None => {
                        let reason = match &note {
                            Some(n) => format!("rejected by {by}: {n}"),
                            None => format!("rejected by {by}"),
                        };
                        self.finish(
                            &wf,
                            &mut run,
                            Some(&step),
                            RunStatus::Cancelled,
                            Some(reason),
                        )
                        .await?;
                    }
                }
            }
        }
        self.inner.wake.notify_one();
        Ok(run)
    }

    /// Settle a run in `NeedsVerification` (see the module documentation).
    pub async fn resolve_verification(
        &self,
        run_id: WorkflowRunId,
        decision: VerificationDecision,
    ) -> AutomationResult<WorkflowRun> {
        let _claim = self
            .claim(run_id)
            .ok_or_else(|| AutomationError::Conflict(format!("run {run_id} is busy; try again")))?;
        let mut run = self
            .store()
            .get_run(run_id)
            .await?
            .ok_or_else(|| AutomationError::not_found("workflow run", run_id))?;
        if run.status != RunStatus::NeedsVerification {
            return Err(AutomationError::Conflict(format!(
                "run {run_id} does not need verification (it is {})",
                run.status.as_str()
            )));
        }
        let wf = self.definition_of(&run).await?;
        let step_id = run.current_step.clone().ok_or_else(|| {
            AutomationError::Corrupt(format!("run {run_id} needs verification without a step"))
        })?;
        let mut step = self
            .store()
            .get_step(run_id, &step_id)
            .await?
            .ok_or_else(|| {
                AutomationError::Corrupt(format!("run {run_id}: no record for step {step_id}"))
            })?;
        let now = self.now();
        match decision {
            VerificationDecision::Retry => {
                step.status = StepStatus::Interrupted;
                run.status = RunStatus::Queued;
                run.error = None;
                self.store().save_run_and_step(&run, &step).await?;
            }
            VerificationDecision::MarkSucceeded { output } => {
                step.status = StepStatus::Succeeded;
                step.output = Some(output);
                step.error = None;
                step.finished_at = Some(now);
                run.status = RunStatus::Queued;
                run.error = None;
                run.current_step = wf.spec.step(&step_id).and_then(|s| s.next.clone());
                self.store().save_run_and_step(&run, &step).await?;
            }
            VerificationDecision::Fail => {
                step.status = StepStatus::Failed;
                step.finished_at = Some(now);
                let message = step.error.clone().unwrap_or_else(|| {
                    "interrupted; marked as failed after verification".to_string()
                });
                self.finish(&wf, &mut run, Some(&step), RunStatus::Failed, Some(message))
                    .await?;
            }
        }
        self.inner.wake.notify_one();
        Ok(run)
    }

    pub(super) async fn definition_of(&self, run: &WorkflowRun) -> AutomationResult<Workflow> {
        self.store()
            .get_version(run.workflow_id, run.workflow_version)
            .await?
            .ok_or_else(|| {
                AutomationError::Corrupt(format!(
                    "definition {} v{} of run {} is missing",
                    run.workflow_id, run.workflow_version, run.id
                ))
            })
    }

    // -- recovery ------------------------------------------------------------------

    /// Call once at startup, before the scheduler runs: finds runs that were
    /// `Running` when the process stopped and decides how each continues.
    /// See the module documentation for the rules.
    pub async fn recover(&self) -> AutomationResult<RecoveryReport> {
        let mut report = RecoveryReport::default();
        for mut run in self.store().runs_with_status(RunStatus::Running).await? {
            let Some(_claim) = self.claim(run.id) else {
                continue;
            };
            self.recover_run(&mut run, &mut report).await?;
        }
        if !report.requeued.is_empty() {
            self.inner.wake.notify_one();
        }
        Ok(report)
    }

    /// Settle one orphaned `Running` run. The caller holds the claim.
    pub(super) async fn recover_run(
        &self,
        run: &mut WorkflowRun,
        report: &mut RecoveryReport,
    ) -> AutomationResult<()> {
        let step = match &run.current_step {
            Some(id) => self.store().get_step(run.id, id).await?,
            None => None,
        };
        let Some(mut step) = step.filter(|s| s.status == StepStatus::Running) else {
            // Stopped between steps: nothing was in flight.
            run.status = RunStatus::Queued;
            self.store().save_run(run).await?;
            report.requeued.push(run.id);
            return Ok(());
        };
        let wf = self.definition_of(run).await?;
        let action_kind = wf.spec.step(&step.step_id).and_then(|s| match &s.kind {
            StepKind::Action { action, .. } => Some(action.kind.clone()),
            _ => None,
        });
        step.interruptions += 1;
        match action_kind {
            Some(kind) if !self.inner.catalog.is_idempotent(&kind) => {
                let message = format!(
                    "the app stopped while action '{kind}' was running; it is not declared idempotent, so it is unknown whether it took effect"
                );
                step.status = StepStatus::Interrupted;
                step.error = Some(message.clone());
                run.status = RunStatus::NeedsVerification;
                run.error = Some(message);
                run.wake_at = None;
                self.store().save_run_and_step(run, &step).await?;
                report.needs_verification.push(run.id);
            }
            _ if step.interruptions > self.inner.config.max_interruptions => {
                let message = format!(
                    "step '{}' was interrupted {} times; giving up",
                    step.step_id, step.interruptions
                );
                self.fail(&wf, run, step, message).await?;
                report.failed.push(run.id);
            }
            _ => {
                step.status = StepStatus::Interrupted;
                run.status = RunStatus::Queued;
                self.store().save_run_and_step(run, &step).await?;
                report.requeued.push(run.id);
            }
        }
        Ok(())
    }
}
