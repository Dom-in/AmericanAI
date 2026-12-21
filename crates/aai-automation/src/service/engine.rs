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
    ApprovalDecisionRecord, ApprovalSource, ApprovalState, ConcurrencyPolicy, IfUnanswered,
    RunStatus, Step, StepKind, StepRun, StepStatus, StopOutcome, TriggerKind, Workflow,
    WorkflowRun, WorkflowSpec,
};
use crate::template;
use aai_core::{ApprovalDecision, EventKind};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

mod action;
mod ask;
mod decide;
mod drive;
mod wait;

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
    /// What happens at `run.wake_at` without an answer. `None`: it waits.
    pub if_unanswered: Option<IfUnanswered>,
    /// Name of the step an approval lets run; `None` when nothing follows.
    pub then: Option<String>,
}

/// [`PendingApproval::if_unanswered`] and [`PendingApproval::then`] of the held step.
fn consequences(spec: &WorkflowSpec, step_id: &str) -> (Option<IfUnanswered>, Option<String>) {
    let Some(held) = spec.step(step_id) else {
        return (None, None);
    };
    let StepKind::Approval {
        timeout_secs,
        if_unanswered,
        ..
    } = &held.kind
    else {
        // A held action runs itself once approved.
        return (None, Some(held.label().to_string()));
    };
    let next = held.next.as_deref().and_then(|id| spec.step(id));
    (
        timeout_secs.map(|_| *if_unanswered),
        next.map(|s| s.label().to_string()),
    )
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
            let spec = self
                .store()
                .get_version(run.workflow_id, run.workflow_version)
                .await?
                .map(|w| w.spec);
            let (if_unanswered, then) = spec
                .as_ref()
                .map(|s| consequences(s, &step_id))
                .unwrap_or_default();
            out.push(PendingApproval {
                run,
                workflow_name: spec.map(|s| s.name).unwrap_or_default(),
                step_id,
                approval,
                if_unanswered,
                then,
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
        // Also for errors that did not come from an action outcome (a stop
        // step's message, a verification failure): the run's error is saved,
        // announced and shown, so it never carries a secret.
        run.error = error.map(|e| aai_security::redact(&e));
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
        let message = aai_security::redact(&message);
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
}

/// Stand-in for "never" that still formats and parses as an ordinary timestamp.
fn far_future(now: DateTime<Utc>) -> DateTime<Utc> {
    now.checked_add_signed(Duration::days(36_500))
        .unwrap_or(now)
}
