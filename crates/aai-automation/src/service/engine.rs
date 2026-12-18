//! Durable execution of runs.
//!
//! ## The persistence contract
//!
//! A run advances one step at a time and its state is written to the database
//! **before** a step starts (step record `running`, attempt number, rendered
//! input) and **after** it ends (step result and the run's next position, in
//! one transaction). Nothing about a run lives only in memory, so after a
//! crash or restart [`AutomationService::recover`] can tell exactly where each
//! run was:
//!
//! * between steps — it is simply queued again and continues at the next step;
//!   completed steps are never executed again;
//! * inside a control step or an action the catalog declares **idempotent** —
//!   the step is executed again *with the same attempt number and therefore the
//!   same idempotency key*, so the application can recognise a side effect it
//!   already performed;
//! * inside an action that is **not idempotent** (or not in the catalog) — the
//!   engine cannot know whether the side effect happened. It does not guess:
//!   the run becomes `NeedsVerification` and waits for a person to choose
//!   retry, mark-as-done or fail ([`AutomationService::resolve_verification`]).
//!   The same applies when such an action times out.
//!
//! Waiting is also state, not a sleeping task: delays, retry backoff, event
//! waits and approvals are a persisted `wake_at` and status, picked up by the
//! scheduler tick. That is what makes them survive restarts and lets tests
//! run on an injected clock.

use super::trigger::{EventDispatch, Incoming};
use super::{AutomationService, RunClaim};
use crate::action::{ActionCall, ActionOutcome, ApprovalGrant, RunContext};
use crate::error::{AutomationError, AutomationResult};
use crate::ids::WorkflowRunId;
use crate::model::{
    ApprovalDecisionRecord, ApprovalSource, ApprovalState, ConcurrencyPolicy, RunStatus, Step,
    StepKind, StepRun, StepStatus, StopOutcome, TriggerKind, Workflow, WorkflowRun,
};
use crate::template;
use aai_core::{ApprovalDecision, EventKind};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// A run with its step records and the definition version it executes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunDetail {
    pub run: WorkflowRun,
    /// In execution order.
    pub steps: Vec<StepRun>,
    /// The exact definition the run uses (not necessarily the current one).
    pub workflow: Option<Workflow>,
}

/// An approval a person has to decide.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendingApproval {
    pub run: WorkflowRun,
    pub workflow_name: String,
    pub step_id: String,
    pub approval: ApprovalState,
}

/// What [`AutomationService::recover`] found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecoveryReport {
    /// Interrupted runs that will continue.
    pub requeued: Vec<WorkflowRunId>,
    /// Runs stopped for a human decision: a non-idempotent action was interrupted.
    pub needs_verification: Vec<WorkflowRunId>,
    /// Runs failed because the same step was interrupted too many times.
    pub failed: Vec<WorkflowRunId>,
}

/// A person's answer for a run in `NeedsVerification`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum VerificationDecision {
    /// The action did not happen (or repeating it is acceptable): run it again.
    Retry,
    /// The action did happen: record this output and continue with the next step.
    MarkSucceeded { output: Value },
    /// Give up on the run.
    Fail,
}

/// Whether the drive loop goes on to the next step or leaves the run alone.
enum Flow {
    Continue,
    Stop,
}

fn random_unit() -> f64 {
    let mut b = [0u8; 8];
    match getrandom::fill(&mut b) {
        Ok(()) => (u64::from_le_bytes(b) >> 11) as f64 / (1u64 << 53) as f64,
        Err(e) => {
            tracing::warn!(error = %e, "automation: random source unavailable, retry jitter disabled");
            0.5
        }
    }
}

fn deadline(wf: &Workflow, run: &WorkflowRun) -> Option<DateTime<Utc>> {
    let secs = i64::try_from(wf.spec.run_timeout_secs?).ok()?;
    run.started_at?
        .checked_add_signed(Duration::try_seconds(secs)?)
}

/// When a suspended run must next be looked at: the step's own wake time or
/// the run deadline, whichever comes first.
fn wake_time(
    wf: &Workflow,
    run: &WorkflowRun,
    step_wake: Option<DateTime<Utc>>,
) -> Option<DateTime<Utc>> {
    match (step_wake, deadline(wf, run)) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

fn after_secs(now: DateTime<Utc>, secs: u64) -> DateTime<Utc> {
    i64::try_from(secs)
        .ok()
        .and_then(Duration::try_seconds)
        .and_then(|d| now.checked_add_signed(d))
        .unwrap_or_else(|| far_future(now))
}

pub(super) fn new_step(run: &mut WorkflowRun, step_id: &str, now: DateTime<Utc>) -> StepRun {
    let seq = run.steps_started;
    run.steps_started += 1;
    StepRun {
        run_id: run.id,
        step_id: step_id.to_string(),
        seq,
        status: StepStatus::Running,
        attempts: 0,
        interruptions: 0,
        input: None,
        output: None,
        error: None,
        approval: None,
        wake_at: None,
        started_at: now,
        finished_at: None,
    }
}

impl AutomationService {
    // -- queries ---------------------------------------------------------------

    pub async fn get_run(&self, id: WorkflowRunId) -> AutomationResult<RunDetail> {
        let run = self
            .store()
            .get_run(id)
            .await?
            .ok_or_else(|| AutomationError::not_found("workflow run", id))?;
        let steps = self.store().steps_of(id).await?;
        let workflow = self
            .store()
            .get_version(run.workflow_id, run.workflow_version)
            .await?;
        Ok(RunDetail {
            run,
            steps,
            workflow,
        })
    }

    /// Every approval currently waiting for a decision, oldest run first.
    pub async fn pending_approvals(&self) -> AutomationResult<Vec<PendingApproval>> {
        let mut out = Vec::new();
        for run in self
            .store()
            .runs_with_status(RunStatus::WaitingApproval)
            .await?
        {
            let Some(step_id) = run.current_step.clone() else {
                continue;
            };
            let Some(step) = self.store().get_step(run.id, &step_id).await? else {
                continue;
            };
            let Some(approval) = step.approval else {
                continue;
            };
            let workflow_name = self
                .store()
                .get_version(run.workflow_id, run.workflow_version)
                .await?
                .map(|w| w.spec.name)
                .unwrap_or_default();
            out.push(PendingApproval {
                run,
                workflow_name,
                step_id,
                approval,
            });
        }
        Ok(out)
    }

    /// The document conditions and templates are evaluated against.
    async fn context(&self, wf: &Workflow, run: &WorkflowRun) -> AutomationResult<Value> {
        let steps: serde_json::Map<String, Value> = self
            .store()
            .steps_of(run.id)
            .await?
            .into_iter()
            .map(|s| (s.step_id, json!({"status": s.status, "output": s.output, "error": s.error, "attempts": s.attempts})))
            .collect();
        let check = steps
            .get(crate::precheck::PRE_CHECK_STEP)
            .and_then(|s| s.get("output"))
            .cloned()
            .unwrap_or(Value::Null);
        Ok(json!({
            "trigger": {"kind": run.trigger.kind, "payload": run.trigger.payload, "event": run.trigger.event, "actor": run.trigger.actor},
            "payload": run.trigger.payload,
            "steps": steps,
            "check": check,
            "run": {"id": run.id, "created_at": run.created_at, "started_at": run.started_at},
            "workflow": {"id": wf.id, "name": wf.spec.name, "version": wf.version, "company": wf.spec.company, "preferred_model": wf.spec.preferred_model},
        }))
    }

    // -- finishing ---------------------------------------------------------------

    /// Move a run to a terminal status, persist (with the step record, when
    /// given), update the automation's health and announce it.
    pub(super) async fn finish(
        &self,
        wf: &Workflow,
        run: &mut WorkflowRun,
        step: Option<&StepRun>,
        status: RunStatus,
        error: Option<String>,
    ) -> AutomationResult<()> {
        let now = self.now();
        if status == RunStatus::Failed {
            run.failed_step = run.current_step.clone();
        }
        run.status = status;
        run.error = error;
        run.current_step = None;
        run.wake_at = None;
        run.finished_at = Some(now);
        let saved = match step {
            Some(s) => self.store().save_run_and_step(run, s).await?,
            None => self.store().save_run(run).await?,
        };
        if saved {
            // Health is recorded before the announcement so the failure event
            // can say whether it opened an incident. A bookkeeping error does
            // not suppress the announcement; it is returned afterwards.
            let health = self.record_outcome(wf, run).await;
            if let Err(e) = &health {
                tracing::error!(run = %run.id, error = %e, "automation: could not record the run's health");
            }
            let extra = health.as_ref().ok().and_then(Option::as_ref);
            self.announce_finished(&wf.spec.name, run, extra);
            health?;
        }
        Ok(())
    }

    fn announce_finished(&self, workflow_name: &str, run: &WorkflowRun, health: Option<&Value>) {
        let duration_ms = match (run.started_at, run.finished_at) {
            (Some(a), Some(b)) => Some((b - a).num_milliseconds()),
            _ => None,
        };
        let silent = matches!(
            run.status,
            RunStatus::SucceededSilently | RunStatus::Cancelled
        );
        let mut payload = json!({
            "workflow_id": run.workflow_id,
            "workflow_name": workflow_name,
            "workflow_version": run.workflow_version,
            "workflow_run_id": run.id,
            "company_id": run.company,
            "trigger_kind": run.trigger.kind,
            "unprompted": run.trigger.kind != TriggerKind::Manual,
            "status": run.status,
            "silent": silent,
            "duration_ms": duration_ms,
        });
        let (kind, summary) = match run.status {
            RunStatus::Failed => {
                payload["error"] = json!(run.error);
                payload["step_id"] = json!(run.failed_step);
                if let Some(Value::Object(fields)) = health {
                    for (k, v) in fields {
                        payload[k.as_str()] = v.clone();
                    }
                }
                (
                    EventKind::WorkflowFailed,
                    format!(
                        "Workflow \"{workflow_name}\" failed: {}",
                        run.error.as_deref().unwrap_or("unknown error")
                    ),
                )
            }
            RunStatus::SucceededSilently => (
                EventKind::WorkflowCompleted,
                format!("Workflow \"{workflow_name}\" finished with nothing to report"),
            ),
            RunStatus::Cancelled => {
                payload["reason"] = json!(run.error);
                (
                    EventKind::WorkflowCompleted,
                    format!("Workflow \"{workflow_name}\" was cancelled"),
                )
            }
            _ => (
                EventKind::WorkflowCompleted,
                format!("Workflow \"{workflow_name}\" completed"),
            ),
        };
        self.emit(kind, summary, payload);
    }

    /// Record a failed step and fail the run.
    async fn fail(
        &self,
        wf: &Workflow,
        run: &mut WorkflowRun,
        mut step: StepRun,
        message: String,
    ) -> AutomationResult<Flow> {
        step.status = StepStatus::Failed;
        step.error = Some(message.clone());
        step.wake_at = None;
        step.finished_at = Some(self.now());
        self.finish(wf, run, Some(&step), RunStatus::Failed, Some(message))
            .await?;
        Ok(Flow::Stop)
    }

    /// Record a finished step and move the run to `next` (or finish it).
    async fn advance(
        &self,
        wf: &Workflow,
        run: &mut WorkflowRun,
        mut step: StepRun,
        status: StepStatus,
        next: Option<&str>,
    ) -> AutomationResult<Flow> {
        step.status = status;
        step.wake_at = None;
        step.finished_at = Some(self.now());
        match next {
            Some(next) => {
                run.status = RunStatus::Running;
                run.current_step = Some(next.to_string());
                run.wake_at = None;
                Ok(if self.store().save_run_and_step(run, &step).await? {
                    Flow::Continue
                } else {
                    Flow::Stop
                })
            }
            None => {
                self.finish(wf, run, Some(&step), RunStatus::Succeeded, None)
                    .await?;
                Ok(Flow::Stop)
            }
        }
    }

    /// Persist a suspended step and run. The run is picked up again at
    /// `step.wake_at` (or the run deadline), or by an external decision.
    async fn suspend(
        &self,
        wf: &Workflow,
        run: &mut WorkflowRun,
        step: &StepRun,
        status: RunStatus,
    ) -> AutomationResult<Flow> {
        run.status = status;
        run.wake_at = wake_time(wf, run, step.wake_at);
        self.store().save_run_and_step(run, step).await?;
        Ok(Flow::Stop)
    }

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

    async fn decide(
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

    async fn definition_of(&self, run: &WorkflowRun) -> AutomationResult<Workflow> {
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
    async fn recover_run(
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

    async fn drive_claimed(&self, run_id: WorkflowRunId, claim: &RunClaim) -> AutomationResult<()> {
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
                if let super::gate::Gate::Stopped = self.gate(&wf, &mut run, claim).await? {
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
    async fn run_sleep(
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
    async fn run_gate(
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

    async fn run_wait_for_event(
        &self,
        wf: &Workflow,
        run: &mut WorkflowRun,
        step: &Step,
        existing: Option<StepRun>,
        now: DateTime<Utc>,
    ) -> AutomationResult<Flow> {
        let StepKind::WaitForEvent {
            kinds,
            topics,
            filter,
            timeout_secs,
            on_timeout,
        } = &step.kind
        else {
            return Err(AutomationError::Corrupt(format!(
                "step {} is not a wait_for_event step",
                step.id
            )));
        };
        if let Some(mut record) = existing {
            if record.status == StepStatus::WaitingEvent && record.wake_at.is_some_and(|w| w <= now)
            {
                record.error = Some(format!("no matching event arrived within {timeout_secs} s"));
                return match on_timeout {
                    Some(target) => {
                        self.advance(wf, run, record, StepStatus::TimedOut, Some(target))
                            .await
                    }
                    None => {
                        record.status = StepStatus::TimedOut;
                        record.finished_at = Some(now);
                        record.wake_at = None;
                        let message = format!("step '{}' timed out waiting for an event", step.id);
                        self.finish(wf, run, Some(&record), RunStatus::Failed, Some(message))
                            .await?;
                        Ok(Flow::Stop)
                    }
                };
            }
            return self
                .suspend(wf, run, &record, RunStatus::WaitingEvent)
                .await;
        }

        // First entry. The awaited event may already have happened (an agent
        // that finished before this step began): look at what the durable log
        // recorded since the previous step ended.
        let since = self
            .store()
            .steps_of(run.id)
            .await?
            .iter()
            .filter_map(|s| s.finished_at)
            .max()
            .or(run.started_at)
            .unwrap_or(run.created_at);
        let mut record = new_step(run, &step.id, now);
        record.attempts = 1;
        record.input = Some(
            json!({"kinds": kinds, "topics": topics, "filter": filter.source(), "timeout_secs": timeout_secs}),
        );
        if self.inner.config.event_lookback > 0 {
            let mut doc = self.context(wf, run).await?;
            let mut recent = self
                .inner
                .db
                .events()
                .recent(self.inner.config.event_lookback)
                .await?;
            recent.reverse();
            for event in recent.iter().filter(|e| e.at >= since) {
                let incoming = Incoming::from_event(event);
                if !incoming.matches(kinds, topics) {
                    continue;
                }
                doc["event"] = incoming.document();
                match filter.eval(&doc) {
                    Ok(true) => {
                        record.output = Some(incoming.document());
                        return self
                            .advance(wf, run, record, StepStatus::Succeeded, step.next.as_deref())
                            .await;
                    }
                    Ok(false) => {}
                    Err(e) => {
                        return self
                            .fail(
                                wf,
                                run,
                                record,
                                format!("event filter could not be evaluated: {e}"),
                            )
                            .await;
                    }
                }
            }
        }
        record.status = StepStatus::WaitingEvent;
        record.wake_at = Some(after_secs(now, *timeout_secs));
        self.suspend(wf, run, &record, RunStatus::WaitingEvent)
            .await
    }

    /// Hand an incoming event to every run waiting for one.
    pub(crate) async fn resume_waiters(
        &self,
        incoming: &Incoming,
        report: &mut EventDispatch,
    ) -> AutomationResult<()> {
        for waiting in self
            .store()
            .runs_with_status(RunStatus::WaitingEvent)
            .await?
        {
            let Some(_claim) = self.claim(waiting.id) else {
                continue;
            };
            match self.try_resume(waiting.id, incoming).await {
                Ok(true) => report.resumed.push(waiting.id),
                Ok(false) => {}
                Err(e) => {
                    tracing::error!(run = %waiting.id, error = %e, "automation: could not deliver event to waiting run");
                    report.errors.push(format!("run {}: {e}", waiting.id));
                }
            }
        }
        if !report.resumed.is_empty() {
            self.inner.wake.notify_one();
        }
        Ok(())
    }

    /// The caller holds the claim on the run.
    async fn try_resume(
        &self,
        run_id: WorkflowRunId,
        incoming: &Incoming,
    ) -> AutomationResult<bool> {
        let Some(mut run) = self.store().get_run(run_id).await? else {
            return Ok(false);
        };
        if run.status != RunStatus::WaitingEvent {
            return Ok(false);
        }
        let wf = self.definition_of(&run).await?;
        let Some(step_id) = run.current_step.clone() else {
            return Ok(false);
        };
        let Some(step) = wf.spec.step(&step_id) else {
            return Ok(false);
        };
        let StepKind::WaitForEvent {
            kinds,
            topics,
            filter,
            ..
        } = &step.kind
        else {
            return Ok(false);
        };
        if !incoming.matches(kinds, topics) {
            return Ok(false);
        }
        let mut doc = self.context(&wf, &run).await?;
        doc["event"] = incoming.document();
        let holds = filter.eval(&doc).map_err(|e| {
            AutomationError::Corrupt(format!("event filter of step {step_id}: {e}"))
        })?;
        if !holds {
            return Ok(false);
        }
        let Some(mut record) = self.store().get_step(run_id, &step_id).await? else {
            return Ok(false);
        };
        record.status = StepStatus::Succeeded;
        record.output = Some(incoming.document());
        record.wake_at = None;
        record.finished_at = Some(self.now());
        run.status = RunStatus::Queued;
        run.current_step = step.next.clone();
        run.wake_at = None;
        self.store().save_run_and_step(&run, &record).await
    }

    // -- actions ---------------------------------------------------------------------

    async fn run_action(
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

        // Risk gate: the approval policy runs in engine code, whatever the definition says.
        if grant.is_none()
            && self.inner.config.approval_policy.decide(spec.risk, false) != ApprovalDecision::Allow
        {
            record.status = StepStatus::WaitingApproval;
            record.approval = Some(ApprovalState {
                source: ApprovalSource::Risk,
                reference: None,
                prompt: format!(
                    "Workflow \"{}\" wants to run {} ({:?} risk): {}",
                    wf.spec.name, spec.kind, spec.risk, spec.description
                ),
                requested_at: now,
                decision: None,
            });
            return self
                .suspend(wf, run, &record, RunStatus::WaitingApproval)
                .await;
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
                    decision: None,
                });
                self.suspend(wf, run, &record, RunStatus::WaitingApproval)
                    .await
            }
        }
    }
}

/// Stand-in for "never" that still formats and parses as an ordinary timestamp.
fn far_future(now: DateTime<Utc>) -> DateTime<Utc> {
    now.checked_add_signed(Duration::days(36_500))
        .unwrap_or(now)
}
