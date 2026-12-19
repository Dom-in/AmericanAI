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

mod run;
mod step;
pub use run::*;
pub use step::*;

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

#[cfg(test)]
#[path = "model_tests.rs"]
mod tests;
