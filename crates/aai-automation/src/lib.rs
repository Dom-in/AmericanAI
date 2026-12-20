//! AmericanAI automation and scheduling engine.
//!
//! The engine behind "every morning research industry news", "when a GitHub
//! issue appears assign an employee", "when a build fails notify the
//! development manager" and "when a model becomes available retry queued
//! work". It is a persistent engine of our own on SQLite (see
//! `docs/research/TECHNOLOGY_DECISIONS.md`, ADR-19: no Temporal/Restate), and
//! it knows nothing about tasks, employees or agents: domain work is done by
//! an [`ActionExecutor`] the application implements.
//!
//! ## Map
//!
//! | Module | Responsibility |
//! |---|---|
//! | [`model`] | Workflow definitions (versioned, JSON), triggers, steps, run and step records |
//! | [`condition`] | The condition language: parse, statically check, evaluate |
//! | [`template`] | `{{ path }}` substitution in action parameters |
//! | [`path`] | Field paths shared by both |
//! | [`phrase`] | Schedules in plain words (English, Polish), read without a model |
//! | [`cron`], [`schedule`] | Cron expressions, presets, time zones and daylight saving |
//! | [`action`] | [`ActionExecutor`], [`ActionCatalog`], [`SecretLookup`], [`EmergencyStop`] |
//! | [`validate`] | Save-time validation returning every problem |
//! | [`webhook`] | Tokens, HMAC verification, [`WebhookResult`] |
//! | [`service`] | [`AutomationService`]: CRUD, triggers, durable execution, scheduler |
//! | [`templates`] | Starter workflows as data |
//! | [`cost_check`] | The owner's per-run cost limit and the estimate it is checked against |
//! | [`precheck`] | Cheap, model-free checks that decide whether a run's steps run at all |
//! | [`health`] | Failure streaks, incidents, the health summary |
//! | [`clock`] | Injectable time |
//!
//! ## Using it
//!
//! ```ignore
//! let catalog = ActionCatalog::new();
//! for action in aai_automation::templates::suggested_actions() {
//!     catalog.register(action);
//! }
//! let automation = AutomationService::builder(db, bus, Arc::new(MyExecutor))
//!     .catalog(catalog)
//!     .secrets(Arc::new(MySecrets))
//!     .emergency_stop(estop_flag)          // Arc<AtomicBool>
//!     .build();
//! tokio::spawn({ let a = automation.clone(); async move { a.run_loop(shutdown_rx).await } });
//! ```
//!
//! `run_loop` recovers interrupted runs, fires schedules, executes runs and
//! listens to the event bus. Webhooks reach the engine through
//! `handle_webhook`; things without an `EventKind` through `on_signal`.
//!
//! ## Design notes worth knowing before integrating
//!
//! * **Quiet by design.** An action may answer [`ActionOutcome::NothingToReport`];
//!   the run then ends as `SucceededSilently` and `WorkflowCompleted` carries
//!   `silent: true` so the notification layer stays quiet.
//! * **Unprompted output is marked.** Every event and every [`RunContext`]
//!   carries `unprompted` (true unless a person started the run by hand).
//! * **Events are hints, the tables are the truth.** Runs are persisted before
//!   they are announced; a lost bus event never loses a run.

pub mod action;
pub mod after;
pub mod ask;
pub mod clock;
pub mod condition;
pub mod cost_check;
pub mod cron;
pub mod error;
mod gate_store;
pub mod health;
mod health_store;
pub mod hooks;
pub mod ids;
pub mod model;
pub mod path;
pub mod phrase;
pub mod precheck;
pub mod schedule;
pub mod service;
mod store;
pub mod template;
pub mod templates;
pub mod validate;
pub mod webhook;

pub use action::{
    ActionCall, ActionCatalog, ActionExecutor, ActionOutcome, ActionSpec, ApprovalGrant,
    EmergencyStop, NoSecrets, RunContext, SecretLookup,
};
pub use chrono_tz::Tz;
pub use clock::{Clock, ManualClock, SystemClock};
pub use condition::{Condition, ConditionError, Expr};
pub use cost_check::{NoCostEstimate, RunCostEstimate};
pub use error::{AutomationError, AutomationResult};
pub use health::{
    AutomationHealth, CheckHealth, CheckOutcome, CompanyModelRuns, FailureRecord, HealthStatus,
    HealthSummary, HumanActor, Incident, ModelRunUsage,
};
pub use ids::{IncidentId, WorkflowId, WorkflowRunId};
pub use model::{
    ApprovalDecisionRecord, ApprovalSource, ApprovalState, ConcurrencyPolicy, Edge, EdgeLabel,
    IfUnanswered, Position, RetryPolicy, RunStatus, SCHEMA_VERSION, Step, StepKind, StepRun,
    StepStatus, StopOutcome, Trigger, TriggerInfo, TriggerKind, Workflow, WorkflowRun,
    WorkflowSpec,
};
pub use precheck::{CheckOutput, CheckProbe, NoProbes, PreCheck, ProbeContext, ProbeFindings};
pub use schedule::{MissedRunPolicy, Schedule, ScheduleSpec, Weekday};
pub use service::{
    AutomationService, AutomationServiceBuilder, EngineConfig, EventDispatch, PendingApproval,
    RecoveryReport, RunDetail, RunOptions, Signal, SkipReason, TickReport, TriggerOutcome,
    UpcomingRun, VerificationDecision,
};
pub use store::{Page, RunFilter, WorkflowFilter, WorkflowStats};
pub use templates::WorkflowTemplate;
pub use validate::{Severity, ValidationProblem};
pub use webhook::WebhookResult;
