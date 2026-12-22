//! [`AutomationService`]: the public face of the engine.
//!
//! The service is cheap to clone; all clones share state. Responsibilities are
//! split across this module's files:
//!
//! * `mod.rs` — construction and queries;
//! * `workflows.rs` — workflow CRUD, versioning, templates and imports;
//! * `trigger.rs` — turning a trigger (manual, event, signal) into a queued run,
//!   with rate caps, concurrency policy, de-duplication and loop protection;
//! * `engine.rs` — executing a run step by step, durably; approvals; recovery;
//! * `scheduler.rs` — `tick`, the background loop and the schedule calendar;
//! * `webhook.rs` — the pure webhook request handler;
//! * `cost.rs` — owners' per-run cost limits;
//! * `after.rs` — starting an automation after another one succeeded;
//! * `options.rs` — the owner's missed-run, retry and run-after choices;
//! * `gate.rs` — holds, pre-checks, daily model-run caps, health bookkeeping;
//! * `check.rs` — choosing a pre-check and reading what checks came to;
//! * `health.rs` — the health API (summary, incidents, acknowledgement).

mod after;
mod check;
mod cost;
mod engine;
mod gate;
mod health;
mod hooks;
mod options;
mod scheduler;
mod trigger;
mod webhook;
mod workflows;

pub use after::STARTED_AFTER_AUTOMATION;
pub use engine::{PendingApproval, RecoveryReport, RunDetail, VerificationDecision};
pub use hooks::STARTED_BY_AUTOMATION;
pub use options::{MAX_FIRST_RETRY_WAIT_SECS, MAX_RETRIES, MIN_RETRY_WAIT_SECS, RunOptions};
pub use scheduler::{TickReport, UpcomingRun};
pub use trigger::{EventDispatch, Signal, SkipReason, TriggerOutcome};

use crate::action::{ActionCatalog, ActionExecutor, EmergencyStop, NoSecrets, SecretLookup};
use crate::after::AfterStore;
use crate::clock::{Clock, SystemClock};
use crate::cost_check::{CostCheckStore, NoCostEstimate, RunCostEstimate};
use crate::error::{AutomationError, AutomationResult};
use crate::gate_store::GateStore;
use crate::health_store::HealthStore;
use crate::ids::{WorkflowId, WorkflowRunId};
use crate::model::{Trigger, Workflow, WorkflowRun, WorkflowSpec};
use crate::precheck::{CheckProbe, NoProbes};
use crate::store::{Page, RunFilter, Store, WorkflowFilter, WorkflowStats};
use crate::validate::{self, Severity, ValidationProblem};
use crate::webhook::generate_token;
use aai_core::{ApprovalPolicy, Event, EventBus, EventKind};
use aai_storage::Db;
use chrono::{DateTime, Utc};
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, PoisonError};
use tokio::sync::{Notify, Semaphore};

/// Tunables of the engine. The defaults suit a desktop installation.
#[derive(Debug, Clone)]
pub struct EngineConfig {
    /// Decides which actions are held for human approval based on their
    /// catalog risk level, in addition to explicit approval steps.
    pub approval_policy: ApprovalPolicy,
    /// Per-attempt time limit for actions without their own `timeout_secs`.
    pub default_step_timeout: std::time::Duration,
    /// Runs per rolling hour for workflows that set no `max_runs_per_hour`.
    /// The backstop against a trigger that fires in a tight loop.
    pub default_max_runs_per_hour: Option<u32>,
    /// A schedule that fires later than this after its due time counts as
    /// *missed* and is handled by its missed-run policy instead of as on time.
    pub misfire_grace: chrono::Duration,
    /// How many times one step may be found interrupted at startup before the
    /// run is failed instead of retried (a step that crashes the app).
    pub max_interruptions: u32,
    pub max_webhook_body_bytes: usize,
    /// Accepted distance between a webhook timestamp header and now.
    pub webhook_timestamp_tolerance: chrono::Duration,
    /// Runs executing at the same time under [`AutomationService::run_loop`].
    pub max_concurrent_runs: usize,
    /// Longest the background loop sleeps between checks.
    pub max_idle: std::time::Duration,
    /// How long event and webhook de-duplication records are kept.
    pub dedup_retention: chrono::Duration,
    /// How many recent events of the durable log a `wait_for_event` step
    /// examines when it starts, to catch an event that arrived just before it
    /// began waiting. 0 disables the lookback.
    pub event_lookback: i64,
    /// Model runs per calendar day for automations that set no
    /// `max_model_runs_per_day`. Only unprompted runs are refused.
    pub default_max_model_runs_per_day: Option<u32>,
    /// Model runs per calendar day across one company's automations, for
    /// companies without their own setting (`set_company_model_cap`).
    pub default_company_max_model_runs_per_day: Option<u32>,
    /// Time zone whose midnight starts a new counting day for the caps.
    /// Set it to the owner's zone.
    pub day_zone: chrono_tz::Tz,
    /// Longest a pre-check may take before it counts as failed.
    pub pre_check_timeout: std::time::Duration,
    /// Wait after the first failed pre-check; doubled per further failure.
    pub pre_check_backoff_initial: chrono::Duration,
    /// Longest wait between failed pre-checks.
    pub pre_check_backoff_max: chrono::Duration,
    /// Failed runs in a row after which an automation needs attention.
    pub attention_after_failures: u32,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            approval_policy: ApprovalPolicy::default(),
            default_step_timeout: std::time::Duration::from_secs(600),
            default_max_runs_per_hour: Some(120),
            misfire_grace: chrono::Duration::seconds(120),
            max_interruptions: 3,
            max_webhook_body_bytes: 1024 * 1024,
            webhook_timestamp_tolerance: chrono::Duration::minutes(5),
            max_concurrent_runs: 8,
            max_idle: std::time::Duration::from_secs(30),
            dedup_retention: chrono::Duration::days(30),
            event_lookback: 500,
            default_max_model_runs_per_day: Some(48),
            default_company_max_model_runs_per_day: None,
            day_zone: chrono_tz::UTC,
            pre_check_timeout: std::time::Duration::from_secs(30),
            pre_check_backoff_initial: chrono::Duration::minutes(15),
            pre_check_backoff_max: chrono::Duration::hours(4),
            attention_after_failures: 3,
        }
    }
}

pub(crate) struct Inner {
    pub db: Db,
    pub store: Store,
    pub health: HealthStore,
    pub gates: GateStore,
    pub cost_checks: CostCheckStore,
    pub after: AfterStore,
    pub cost_estimate: Arc<dyn RunCostEstimate>,
    pub probe: Arc<dyn CheckProbe>,
    pub bus: EventBus,
    pub catalog: ActionCatalog,
    pub executor: Arc<dyn ActionExecutor>,
    pub secrets: Arc<dyn SecretLookup>,
    pub clock: Arc<dyn Clock>,
    pub estop: Arc<dyn EmergencyStop>,
    pub config: EngineConfig,
    /// Runs currently being driven in this process, with their cancel signal.
    pub active: Mutex<HashMap<WorkflowRunId, Arc<Notify>>>,
    /// Serialises "check limits, then record the run" so concurrent triggers
    /// cannot both slip under a cap or a skip-if-running check.
    pub admission: tokio::sync::Mutex<()>,
    /// Wakes the background loop when there is new work.
    pub wake: Notify,
    pub permits: Arc<Semaphore>,
}

/// Builder for [`AutomationService`].
pub struct AutomationServiceBuilder {
    db: Db,
    bus: EventBus,
    executor: Arc<dyn ActionExecutor>,
    catalog: ActionCatalog,
    secrets: Arc<dyn SecretLookup>,
    clock: Arc<dyn Clock>,
    estop: Arc<dyn EmergencyStop>,
    probe: Arc<dyn CheckProbe>,
    cost_estimate: Arc<dyn RunCostEstimate>,
    config: EngineConfig,
}

impl AutomationServiceBuilder {
    /// The application's pre-check probes (feeds, APIs, repositories).
    /// Without one, `probe` pre-checks fail visibly.
    pub fn probe(mut self, probe: Arc<dyn CheckProbe>) -> Self {
        self.probe = probe;
        self
    }

    /// The catalog of actions workflows may use. Shared: actions registered
    /// later through any clone are visible to the service.
    pub fn catalog(mut self, catalog: ActionCatalog) -> Self {
        self.catalog = catalog;
        self
    }

    pub fn secrets(mut self, secrets: Arc<dyn SecretLookup>) -> Self {
        self.secrets = secrets;
        self
    }

    pub fn clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    /// The application's emergency-stop flag (an `Arc<AtomicBool>` works).
    pub fn emergency_stop(mut self, estop: Arc<dyn EmergencyStop>) -> Self {
        self.estop = estop;
        self
    }

    /// What one run of an automation is expected to cost, for owners' per-run
    /// cost limits. Without one, every run of an automation with a limit
    /// waits for a person.
    pub fn cost_estimate(mut self, estimate: Arc<dyn RunCostEstimate>) -> Self {
        self.cost_estimate = estimate;
        self
    }

    pub fn config(mut self, config: EngineConfig) -> Self {
        self.config = config;
        self
    }

    pub fn build(self) -> AutomationService {
        let permits = Arc::new(Semaphore::new(self.config.max_concurrent_runs.max(1)));
        AutomationService {
            inner: Arc::new(Inner {
                store: Store::new(self.db.pool().clone()),
                health: HealthStore::new(self.db.pool().clone()),
                gates: GateStore::new(self.db.pool().clone()),
                cost_checks: CostCheckStore::new(self.db.pool().clone()),
                after: AfterStore::new(self.db.pool().clone()),
                cost_estimate: self.cost_estimate,
                probe: self.probe,
                db: self.db,
                bus: self.bus,
                catalog: self.catalog,
                executor: self.executor,
                secrets: self.secrets,
                clock: self.clock,
                estop: self.estop,
                config: self.config,
                active: Mutex::new(HashMap::new()),
                admission: tokio::sync::Mutex::new(()),
                wake: Notify::new(),
                permits,
            }),
        }
    }
}

#[derive(Clone)]
pub struct AutomationService {
    pub(crate) inner: Arc<Inner>,
}

impl AutomationService {
    /// Start building a service. Defaults: empty catalog, no secrets, system
    /// clock, an emergency stop that is never engaged, [`EngineConfig::default`].
    pub fn builder(
        db: Db,
        bus: EventBus,
        executor: Arc<dyn ActionExecutor>,
    ) -> AutomationServiceBuilder {
        AutomationServiceBuilder {
            db,
            bus,
            executor,
            catalog: ActionCatalog::new(),
            secrets: Arc::new(NoSecrets),
            clock: Arc::new(SystemClock),
            estop: Arc::new(AtomicBool::new(false)),
            probe: Arc::new(NoProbes),
            cost_estimate: Arc::new(NoCostEstimate),
            config: EngineConfig::default(),
        }
    }

    /// The action catalog: register actions here, list them for the editor.
    pub fn catalog(&self) -> &ActionCatalog {
        &self.inner.catalog
    }

    /// The time as the engine sees it.
    pub fn now(&self) -> DateTime<Utc> {
        self.inner.clock.now()
    }

    pub(crate) fn store(&self) -> &Store {
        &self.inner.store
    }

    pub(crate) fn stopped(&self) -> bool {
        self.inner.estop.engaged()
    }

    pub(crate) fn emit(&self, kind: EventKind, summary: String, payload: serde_json::Value) {
        self.inner.bus.publish(Event::new(kind, summary, payload));
    }

    // -- definitions ----------------------------------------------------------

    /// Every problem with a definition, errors and warnings, without saving it.
    pub fn validate(&self, spec: &WorkflowSpec) -> Vec<ValidationProblem> {
        validate::validate(spec, &self.inner.catalog)
    }

    /// Validation as applied on save: errors only, plus token uniqueness.
    async fn check_for_save(
        &self,
        spec: &WorkflowSpec,
        id: Option<WorkflowId>,
    ) -> AutomationResult<()> {
        let mut errors: Vec<ValidationProblem> = self
            .validate(spec)
            .into_iter()
            .filter(|p| p.severity == Severity::Error)
            .collect();
        if let Trigger::Webhook { token, .. } = &spec.trigger
            && self.store().token_in_use(token, id).await?
        {
            errors.push(ValidationProblem {
                severity: Severity::Error,
                path: "trigger.token".into(),
                code: "duplicate_webhook_token".into(),
                message: "another workflow already uses this webhook token".into(),
            });
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(AutomationError::Invalid(errors))
        }
    }

    fn fresh_token() -> AutomationResult<String> {
        generate_token().map_err(AutomationError::BadInput)
    }

    /// (Re)compute the schedule cursor of a workflow from the current time.
    /// One that runs after another automation has none.
    async fn reschedule(&self, wf: &Workflow) -> AutomationResult<()> {
        if self.run_after(wf.id).await?.is_some() {
            return self.store().delete_schedule(wf.id).await;
        }
        match &wf.spec.trigger {
            Trigger::Schedule { schedule } if wf.spec.enabled => {
                let now = self.now();
                let compiled = schedule
                    .compile()
                    .map_err(|e| AutomationError::BadInput(e.to_string()))?;
                match compiled.next_after(now) {
                    Some(next) => self.store().set_schedule(wf.id, next, now).await,
                    None => self.store().delete_schedule(wf.id).await,
                }
            }
            _ => self.store().delete_schedule(wf.id).await,
        }
    }

    // -- runs: queries --------------------------------------------------------

    pub async fn list_runs(&self, filter: &RunFilter) -> AutomationResult<Page<WorkflowRun>> {
        self.store().list_runs(filter).await
    }

    /// Counts by status, average duration and last run, from stored records.
    pub async fn stats(&self, workflow: WorkflowId) -> AutomationResult<WorkflowStats> {
        self.store().stats(workflow).await
    }

    /// Drop event and webhook de-duplication records older than the configured retention.
    pub async fn prune(&self) -> AutomationResult<u64> {
        let before = self.now() - self.inner.config.dedup_retention;
        Ok(self.store().prune_dedup(before).await? + self.inner.after.prune(before).await?)
    }

    // -- in-process run claims ------------------------------------------------

    /// Claim a run for this task. `None` when another task is driving it.
    pub(crate) fn claim(&self, id: WorkflowRunId) -> Option<RunClaim> {
        let mut active = self
            .inner
            .active
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if active.contains_key(&id) {
            return None;
        }
        let cancel = Arc::new(Notify::new());
        active.insert(id, cancel.clone());
        Some(RunClaim {
            inner: self.inner.clone(),
            id,
            cancel,
        })
    }

    pub(crate) fn is_active(&self, id: WorkflowRunId) -> bool {
        self.inner
            .active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains_key(&id)
    }

    /// Ask whichever task is executing the run to abandon its current action.
    pub(crate) fn signal_cancel(&self, id: WorkflowRunId) {
        if let Some(n) = self
            .inner
            .active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&id)
        {
            n.notify_one();
        }
    }
}

/// Exclusive, in-process right to advance one run. Released on drop.
pub(crate) struct RunClaim {
    inner: Arc<Inner>,
    id: WorkflowRunId,
    pub cancel: Arc<Notify>,
}

impl Drop for RunClaim {
    fn drop(&mut self) {
        self.inner
            .active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.id);
    }
}
