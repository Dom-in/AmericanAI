//! Workflow definitions and run records.
//!
//! ## Why a step graph with embedded transitions
//!
//! A workflow is a directed acyclic graph of steps. Each step is a node; its
//! outgoing edges are *fields of the step* (`next`, and for control steps
//! `then`/`otherwise`, `on_timeout`, `on_reject`) rather than a separate edge
//! list. That keeps the two properties a visual editor and the engine both
//! need:
//!
//! * it renders directly as a node graph ([`WorkflowSpec::edges`] yields the
//!   labelled edges, and every step carries an optional canvas `position`);
//! * a step kind can only have the exits that make sense for it — a branch has
//!   exactly a true and a false exit, an action has one — so "an edge labelled
//!   `true` leaving a delay node" cannot be stored at all.
//!
//! Cycles are rejected at validation: every step runs at most once per run, so
//! a step record is identified by `(run id, step id)` and "resume from the last
//! completed step" is unambiguous. Repetition is expressed by the trigger
//! (a schedule), not by looping inside a run.

use crate::action::ActionCall;
use crate::condition::Condition;
use crate::ids::{WorkflowId, WorkflowRunId};
use crate::precheck::PreCheck;
use crate::schedule::Schedule;
use aai_core::EventKind;
use aai_core::id::CompanyId;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Version of the JSON shape of [`WorkflowSpec`]. Bumped on incompatible changes.
pub const SCHEMA_VERSION: u32 = 1;

fn schema_version() -> u32 {
    SCHEMA_VERSION
}

fn enabled_default() -> bool {
    true
}

/// The editable part of a workflow: everything a user or editor supplies.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkflowSpec {
    #[serde(default = "schema_version")]
    pub schema_version: u32,
    /// Owning company; `None` for workflows that belong to the installation.
    #[serde(default)]
    pub company: Option<CompanyId>,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "enabled_default")]
    pub enabled: bool,
    pub trigger: Trigger,
    /// Id of the first step to run.
    pub entry: String,
    pub steps: Vec<Step>,
    /// Default retry policy for action steps (a step may override it).
    #[serde(default)]
    pub retry: RetryPolicy,
    #[serde(default)]
    pub concurrency: ConcurrencyPolicy,
    /// Cost guard: at most this many runs started per rolling hour. `None`
    /// uses the engine default.
    #[serde(default)]
    pub max_runs_per_hour: Option<u32>,
    /// Cost guard: at most this many runs started per rolling 24 hours.
    #[serde(default)]
    pub max_runs_per_day: Option<u32>,
    /// A run still unfinished this long after it started is failed.
    #[serde(default)]
    pub run_timeout_secs: Option<u64>,
    /// A cheap, model-free check that runs before the steps of an unprompted
    /// run; the steps only run when it finds something (see [`crate::precheck`]).
    #[serde(default)]
    pub pre_check: Option<PreCheck>,
    /// Cost guard: at most this many model runs (runs that get past the
    /// pre-check to their steps) per calendar day. `None` uses the engine
    /// default. Runs started by hand are counted but never refused.
    #[serde(default)]
    pub max_model_runs_per_day: Option<u32>,
    /// The model this automation would like its work done with. Only stored
    /// and passed on (`workflow.preferred_model` in the run context); the
    /// application's router decides whether it is available.
    #[serde(default)]
    pub preferred_model: Option<String>,
}

impl WorkflowSpec {
    pub fn new(name: impl Into<String>, trigger: Trigger, steps: Vec<Step>) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            company: None,
            name: name.into(),
            description: String::new(),
            enabled: true,
            trigger,
            entry: steps.first().map(|s| s.id.clone()).unwrap_or_default(),
            steps,
            retry: RetryPolicy::default(),
            concurrency: ConcurrencyPolicy::default(),
            max_runs_per_hour: None,
            max_runs_per_day: None,
            run_timeout_secs: None,
            pre_check: None,
            max_model_runs_per_day: None,
            preferred_model: None,
        }
    }

    pub fn step(&self, id: &str) -> Option<&Step> {
        self.steps.iter().find(|s| s.id == id)
    }

    /// Every edge of the graph, for rendering.
    pub fn edges(&self) -> Vec<Edge> {
        self.steps
            .iter()
            .flat_map(|s| {
                s.exits().into_iter().filter_map(|(label, to)| {
                    Some(Edge {
                        from: s.id.clone(),
                        to: to?.to_string(),
                        label,
                    })
                })
            })
            .collect()
    }
}

/// A stored workflow: the spec plus identity and versioning.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Workflow {
    pub id: WorkflowId,
    /// Starts at 1; every edit of the definition increments it. Runs record
    /// the version they executed.
    pub version: u32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    #[serde(flatten)]
    pub spec: WorkflowSpec,
}

/// A labelled edge of the step graph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Edge {
    pub from: String,
    pub to: String,
    pub label: EdgeLabel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeLabel {
    Next,
    Then,
    Otherwise,
    OnTimeout,
    OnReject,
}

// ---------------------------------------------------------------------------
// Triggers
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Trigger {
    /// Time-based.
    Schedule { schedule: Schedule },
    /// Fired by matching events. An event matches when its kind is in `kinds`
    /// **or** its topic is in `topics`, and `filter` holds.
    ///
    /// `kinds` are events from the application event bus. `topics` are
    /// application-defined signals delivered through
    /// `AutomationService::on_signal` for happenings that have no `EventKind`
    /// (e.g. `github.issue.opened`, `build.failed`, `device.reconnected`).
    ///
    /// The filter sees `event.{id,kind,topic,at,summary,payload}` and
    /// `payload` (the event payload).
    Event {
        #[serde(default)]
        kinds: Vec<EventKind>,
        #[serde(default)]
        topics: Vec<String>,
        #[serde(default)]
        filter: Condition,
    },
    /// Fired by an HTTP request to a URL containing `token`.
    Webhook {
        /// Random, unguessable path token. Leave empty when creating a
        /// workflow and the service generates one.
        #[serde(default)]
        token: String,
        /// Name of the HMAC-SHA256 secret in the application's secret store.
        /// The secret itself is never part of the definition.
        #[serde(default)]
        secret_ref: Option<String>,
    },
    /// Only started explicitly ("Run now").
    Manual,
}

impl Trigger {
    pub fn kind(&self) -> TriggerKind {
        match self {
            Trigger::Schedule { .. } => TriggerKind::Schedule,
            Trigger::Event { .. } => TriggerKind::Event,
            Trigger::Webhook { .. } => TriggerKind::Webhook,
            Trigger::Manual => TriggerKind::Manual,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TriggerKind {
    Schedule,
    Event,
    Webhook,
    Manual,
}

// ---------------------------------------------------------------------------
// Steps
// ---------------------------------------------------------------------------

/// Canvas coordinates for the visual editor. Ignored by the engine.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Position {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    /// Unique within the workflow; letters, digits, `_` and `-`.
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(flatten)]
    pub kind: StepKind,
    /// The step to run after this one. `None` ends the run successfully.
    /// Not used by `branch` and `stop`.
    #[serde(default)]
    pub next: Option<String>,
    #[serde(default)]
    pub position: Option<Position>,
}

impl Step {
    pub fn new(id: impl Into<String>, kind: StepKind) -> Self {
        let id = id.into();
        Self {
            name: id.clone(),
            id,
            kind,
            next: None,
            position: None,
        }
    }

    /// An action step.
    pub fn action(id: impl Into<String>, kind: impl Into<String>, params: Value) -> Self {
        Self::new(
            id,
            StepKind::Action {
                action: ActionCall {
                    kind: kind.into(),
                    params,
                },
                retry: None,
                timeout_secs: None,
            },
        )
    }

    pub fn then(mut self, next: impl Into<String>) -> Self {
        self.next = Some(next.into());
        self
    }

    pub fn named(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    /// Override the workflow's retry policy. Only action steps retry; on any
    /// other kind this does nothing.
    pub fn with_retry(mut self, policy: RetryPolicy) -> Self {
        if let StepKind::Action { retry, .. } = &mut self.kind {
            *retry = Some(policy);
        }
        self
    }

    /// Override the engine's per-attempt time limit. Only action steps have
    /// one; on any other kind this does nothing.
    pub fn with_timeout(mut self, secs: u64) -> Self {
        if let StepKind::Action { timeout_secs, .. } = &mut self.kind {
            *timeout_secs = Some(secs);
        }
        self
    }

    /// Every possible exit of this step: label and target (a `None` target ends the run).
    pub fn exits(&self) -> Vec<(EdgeLabel, Option<&str>)> {
        let next = (EdgeLabel::Next, self.next.as_deref());
        match &self.kind {
            StepKind::Branch {
                then, otherwise, ..
            } => vec![
                (EdgeLabel::Then, then.as_deref()),
                (EdgeLabel::Otherwise, otherwise.as_deref()),
            ],
            StepKind::Stop { .. } => vec![],
            StepKind::WaitForEvent { on_timeout, .. } => {
                vec![next, (EdgeLabel::OnTimeout, on_timeout.as_deref())]
            }
            StepKind::Approval { on_reject, .. } => {
                vec![next, (EdgeLabel::OnReject, on_reject.as_deref())]
            }
            StepKind::Action { .. } | StepKind::Delay { .. } | StepKind::WaitUntil { .. } => {
                vec![next]
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StepKind {
    /// Domain work, performed by the application's `ActionExecutor`.
    Action {
        action: ActionCall,
        /// Overrides the workflow retry policy for this step.
        #[serde(default)]
        retry: Option<RetryPolicy>,
        /// Overrides the engine's default per-attempt time limit.
        #[serde(default)]
        timeout_secs: Option<u64>,
    },
    /// Evaluate a condition and continue with `then` or `otherwise`.
    /// A missing target ends the run successfully.
    Branch {
        condition: Condition,
        #[serde(default)]
        then: Option<String>,
        #[serde(default)]
        otherwise: Option<String>,
    },
    /// Pause for a fixed time. Durable: survives restarts.
    Delay { seconds: u64 },
    /// Pause until a moment in time: an RFC 3339 timestamp, or a template
    /// that renders to one (`{{ trigger.payload.due_at }}`). A moment already
    /// in the past continues immediately.
    WaitUntil { at: String },
    /// Pause until a matching event arrives, or the timeout passes. The filter
    /// sees the run context plus `event` (the candidate event). The matched
    /// event becomes the step's output. On timeout the run continues at
    /// `on_timeout`, or fails when there is none.
    WaitForEvent {
        #[serde(default)]
        kinds: Vec<EventKind>,
        #[serde(default)]
        topics: Vec<String>,
        #[serde(default)]
        filter: Condition,
        timeout_secs: u64,
        #[serde(default)]
        on_timeout: Option<String>,
    },
    /// Pause until a human approves or rejects. On rejection (or timeout) the
    /// run continues at `on_reject`, or is cancelled / failed when there is none.
    Approval {
        /// What the approver is asked; `{{ }}` placeholders are rendered.
        prompt: String,
        #[serde(default)]
        timeout_secs: Option<u64>,
        #[serde(default)]
        on_reject: Option<String>,
    },
    /// End the run here.
    Stop {
        #[serde(default)]
        outcome: StopOutcome,
        #[serde(default)]
        message: String,
    },
}

impl StepKind {
    /// Stable name of the kind, as it appears in JSON.
    pub fn name(&self) -> &'static str {
        match self {
            StepKind::Action { .. } => "action",
            StepKind::Branch { .. } => "branch",
            StepKind::Delay { .. } => "delay",
            StepKind::WaitUntil { .. } => "wait_until",
            StepKind::WaitForEvent { .. } => "wait_for_event",
            StepKind::Approval { .. } => "approval",
            StepKind::Stop { .. } => "stop",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopOutcome {
    #[default]
    Success,
    /// Successful with nothing to report: no notification.
    Silent,
    Failure,
}

// ---------------------------------------------------------------------------
// Policies
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RetryPolicy {
    /// Total attempts including the first. 1 disables retries.
    pub max_attempts: u32,
    /// Wait before the second attempt.
    pub initial_delay_secs: u64,
    /// Each further wait is the previous one times this.
    pub multiplier: f64,
    /// Waits never exceed this.
    pub max_delay_secs: u64,
    /// Randomisation, 0.0..=1.0: each wait is scaled by a random factor in
    /// `[1 - jitter, 1 + jitter]` so simultaneous failures do not retry in step.
    pub jitter: f64,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 3,
            initial_delay_secs: 10,
            multiplier: 2.0,
            max_delay_secs: 600,
            jitter: 0.2,
        }
    }
}

impl RetryPolicy {
    /// Exactly one attempt.
    pub fn none() -> Self {
        Self {
            max_attempts: 1,
            ..Self::default()
        }
    }

    /// Wait before attempt `failed_attempt + 1`, given a random `unit` in `0.0..=1.0`.
    /// Pure, so the backoff curve can be tested without a clock.
    pub fn delay_after(&self, failed_attempt: u32, unit: f64) -> chrono::Duration {
        let exponent = failed_attempt.saturating_sub(1).min(64) as i32;
        let base = (self.initial_delay_secs as f64) * self.multiplier.max(1.0).powi(exponent);
        let capped = base.min(self.max_delay_secs as f64);
        let jitter = self.jitter.clamp(0.0, 1.0);
        let factor = 1.0 - jitter + 2.0 * jitter * unit.clamp(0.0, 1.0);
        let millis = (capped * factor * 1000.0).clamp(0.0, 1000.0 * 86_400.0 * 365.0);
        chrono::Duration::milliseconds(millis as i64)
    }
}

/// What happens when a trigger fires while an earlier run is still active.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConcurrencyPolicy {
    /// Start another run alongside.
    #[default]
    Allow,
    /// Drop the new trigger.
    SkipIfRunning,
    /// Accept the run but start it only after the earlier ones finish.
    Queue,
}

// ---------------------------------------------------------------------------
// Runs
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    /// Accepted, not started yet (or held: emergency stop, `queue` concurrency).
    Queued,
    Running,
    WaitingApproval,
    WaitingEvent,
    /// Waiting for a delay, a wait-until or a retry backoff.
    Sleeping,
    /// The app stopped while a non-idempotent action was executing. Nobody
    /// knows whether its side effect happened; a human must decide
    /// (`AutomationService::resolve_verification`).
    NeedsVerification,
    Succeeded,
    /// Succeeded with nothing to report. Must not raise a notification.
    SucceededSilently,
    Failed,
    Cancelled,
}

impl RunStatus {
    pub const ALL: [RunStatus; 10] = [
        RunStatus::Queued,
        RunStatus::Running,
        RunStatus::WaitingApproval,
        RunStatus::WaitingEvent,
        RunStatus::Sleeping,
        RunStatus::NeedsVerification,
        RunStatus::Succeeded,
        RunStatus::SucceededSilently,
        RunStatus::Failed,
        RunStatus::Cancelled,
    ];

    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            RunStatus::Succeeded
                | RunStatus::SucceededSilently
                | RunStatus::Failed
                | RunStatus::Cancelled
        )
    }

    pub fn as_str(self) -> &'static str {
        match self {
            RunStatus::Queued => "queued",
            RunStatus::Running => "running",
            RunStatus::WaitingApproval => "waiting_approval",
            RunStatus::WaitingEvent => "waiting_event",
            RunStatus::Sleeping => "sleeping",
            RunStatus::NeedsVerification => "needs_verification",
            RunStatus::Succeeded => "succeeded",
            RunStatus::SucceededSilently => "succeeded_silently",
            RunStatus::Failed => "failed",
            RunStatus::Cancelled => "cancelled",
        }
    }
}

/// What started a run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TriggerInfo {
    pub kind: TriggerKind,
    /// Trigger data, available to conditions and templates as
    /// `trigger.payload` (alias `payload`).
    ///
    /// * schedule: `{scheduled_for, catch_up}`
    /// * event: the event payload (the whole event is under `trigger.event`)
    /// * webhook: `{body, headers}`
    /// * manual: whatever the caller passed
    pub payload: Value,
    /// For event triggers: `{id, kind, topic, at, summary}` of the event.
    #[serde(default)]
    pub event: Option<Value>,
    /// Who or what asked, for manual runs.
    #[serde(default)]
    pub actor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkflowRun {
    pub id: WorkflowRunId,
    pub workflow_id: WorkflowId,
    /// The definition version this run executes, fixed when it was triggered.
    pub workflow_version: u32,
    pub company: Option<CompanyId>,
    pub trigger: TriggerInfo,
    pub status: RunStatus,
    /// The step being executed or waited on; `None` once finished.
    pub current_step: Option<String>,
    /// When a sleeping or waiting run is next due (retry, delay, timeout).
    pub wake_at: Option<DateTime<Utc>>,
    /// Why the run failed, was cancelled or needs verification.
    pub error: Option<String>,
    /// The step the failure happened in.
    pub failed_step: Option<String>,
    /// Number of steps started so far.
    pub steps_started: u32,
    /// Action attempts made so far, across all steps.
    pub attempts: u32,
    pub created_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    Running,
    /// Failed, waiting for the backoff before the next attempt.
    Retrying,
    Sleeping,
    WaitingEvent,
    WaitingApproval,
    /// Was executing when the app stopped.
    Interrupted,
    Succeeded,
    Failed,
    TimedOut,
    Rejected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalSource {
    /// An `approval` step in the workflow.
    Gate,
    /// The engine's approval policy held an action because of its risk level.
    Risk,
    /// The action itself answered `NeedsApproval`.
    Action,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApprovalDecisionRecord {
    pub approved: bool,
    /// Who decided (a user name or id supplied by the application).
    pub by: String,
    #[serde(default)]
    pub note: Option<String>,
    pub at: DateTime<Utc>,
}

/// The approval attached to a step, pending or decided.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApprovalState {
    pub source: ApprovalSource,
    /// The application's own approval reference (for `source: action`).
    #[serde(default)]
    pub reference: Option<String>,
    /// What the approver is asked.
    pub prompt: String,
    pub requested_at: DateTime<Utc>,
    #[serde(default)]
    pub decision: Option<ApprovalDecisionRecord>,
}

/// The record of one step within one run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StepRun {
    pub run_id: WorkflowRunId,
    pub step_id: String,
    /// Order in which steps of the run were first started (0-based).
    pub seq: u32,
    pub status: StepStatus,
    /// Attempts started (actions); 1 for control steps.
    pub attempts: u32,
    /// Times the step was found interrupted at startup.
    pub interruptions: u32,
    /// What the step ran with (rendered action parameters, evaluated condition, ...).
    pub input: Option<Value>,
    pub output: Option<Value>,
    pub error: Option<String>,
    pub approval: Option<ApprovalState>,
    /// When the step is next due (retry, delay end, timeout).
    pub wake_at: Option<DateTime<Utc>>,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_grows_exponentially_and_is_capped() {
        let p = RetryPolicy {
            max_attempts: 10,
            initial_delay_secs: 10,
            multiplier: 2.0,
            max_delay_secs: 60,
            jitter: 0.0,
        };
        let secs: Vec<i64> = (1..=5)
            .map(|a| p.delay_after(a, 0.5).num_seconds())
            .collect();
        assert_eq!(secs, [10, 20, 40, 60, 60]);
    }

    #[test]
    fn jitter_stays_within_its_band() {
        let p = RetryPolicy {
            max_attempts: 3,
            initial_delay_secs: 100,
            multiplier: 2.0,
            max_delay_secs: 1000,
            jitter: 0.25,
        };
        assert_eq!(p.delay_after(1, 0.0).num_seconds(), 75);
        assert_eq!(p.delay_after(1, 0.5).num_seconds(), 100);
        assert_eq!(p.delay_after(1, 1.0).num_seconds(), 125);
        // Out-of-range inputs are clamped rather than producing negative waits.
        assert_eq!(p.delay_after(1, 7.0).num_seconds(), 125);
        let wild = RetryPolicy {
            jitter: 9.0,
            multiplier: -3.0,
            ..p
        };
        assert!(wild.delay_after(4, 0.0).num_seconds() >= 0);
        assert!(
            RetryPolicy {
                initial_delay_secs: u64::MAX,
                max_delay_secs: u64::MAX,
                ..RetryPolicy::default()
            }
            .delay_after(99, 1.0)
                > chrono::Duration::zero()
        );
    }

    #[test]
    fn edges_are_derived_from_step_exits() {
        let spec = WorkflowSpec::new(
            "w",
            Trigger::Manual,
            vec![
                Step::new(
                    "check",
                    StepKind::Branch {
                        condition: "payload.ok".into(),
                        then: Some("do".into()),
                        otherwise: None,
                    },
                ),
                Step::action("do", "x.y", Value::Null).then("gate"),
                Step::new(
                    "gate",
                    StepKind::Approval {
                        prompt: "ok?".into(),
                        timeout_secs: None,
                        on_reject: Some("end".into()),
                    },
                )
                .then("end"),
                Step::new(
                    "end",
                    StepKind::Stop {
                        outcome: StopOutcome::Success,
                        message: String::new(),
                    },
                ),
            ],
        );
        let edges: Vec<_> = spec
            .edges()
            .into_iter()
            .map(|e| (e.from, e.to, e.label))
            .collect();
        assert_eq!(
            edges,
            vec![
                ("check".into(), "do".into(), EdgeLabel::Then),
                ("do".into(), "gate".into(), EdgeLabel::Next),
                ("gate".into(), "end".into(), EdgeLabel::Next),
                ("gate".into(), "end".into(), EdgeLabel::OnReject),
            ]
        );
    }
}
