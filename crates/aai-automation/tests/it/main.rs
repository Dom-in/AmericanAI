//! Integration tests for the automation engine, against a real (in-memory or
//! temporary-file) database, a recording executor and a manual clock.

mod approvals;
mod caps;
mod cost_checks;
mod events;
mod execution;
mod health;
mod hooks;
mod precheck_faults;
mod prechecks;
mod recovery;
mod run_options;
mod scheduling;
mod webhooks;
mod workflows;

use aai_automation::*;
use aai_core::id::EventId;
use aai_core::{Event, EventBus, EventKind, RiskLevel};
use aai_storage::Db;
use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub fn utc(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}

/// Thursday.
pub const START: &str = "2026-12-17T10:00:00Z";

pub enum Behave {
    Out(ActionOutcome),
    /// Never returns.
    Hang,
    Panic,
}

pub fn ok(output: Value) -> Behave {
    Behave::Out(ActionOutcome::success(output))
}

pub fn fail(message: &str, retryable: bool) -> Behave {
    Behave::Out(ActionOutcome::failed(message, retryable))
}

#[derive(Clone)]
pub struct Call {
    pub kind: String,
    pub params: Value,
    pub ctx: RunContext,
}

type Hook = Box<dyn Fn(&ActionCall, &RunContext) + Send + Sync>;

/// Records every call; answers from a per-step (or per-kind) script, and with
/// a successful echo when the script is exhausted.
#[derive(Default)]
pub struct Recorder {
    calls: Mutex<Vec<Call>>,
    scripts: Mutex<HashMap<String, VecDeque<Behave>>>,
    hook: Mutex<Option<Hook>>,
}

impl Recorder {
    /// Script the next outcomes for a step id or an action kind.
    pub fn script(&self, key: &str, behaviours: Vec<Behave>) {
        self.scripts
            .lock()
            .unwrap()
            .entry(key.to_string())
            .or_default()
            .extend(behaviours);
    }

    pub fn on_call(&self, hook: impl Fn(&ActionCall, &RunContext) + Send + Sync + 'static) {
        *self.hook.lock().unwrap() = Some(Box::new(hook));
    }

    pub fn calls(&self) -> Vec<Call> {
        self.calls.lock().unwrap().clone()
    }

    /// Calls made for a step id.
    pub fn of(&self, step: &str) -> Vec<Call> {
        self.calls()
            .into_iter()
            .filter(|c| c.ctx.step_id == step)
            .collect()
    }

    pub fn count(&self) -> usize {
        self.calls.lock().unwrap().len()
    }

    /// Step ids in call order.
    pub fn order(&self) -> Vec<String> {
        self.calls().into_iter().map(|c| c.ctx.step_id).collect()
    }
}

#[async_trait]
impl ActionExecutor for Recorder {
    async fn execute(&self, action: &ActionCall, ctx: &RunContext) -> ActionOutcome {
        self.calls.lock().unwrap().push(Call {
            kind: action.kind.clone(),
            params: action.params.clone(),
            ctx: ctx.clone(),
        });
        if let Some(hook) = self.hook.lock().unwrap().as_ref() {
            hook(action, ctx);
        }
        let next = {
            let mut scripts = self.scripts.lock().unwrap();
            let by_step = scripts.get_mut(&ctx.step_id).and_then(VecDeque::pop_front);
            match by_step {
                Some(b) => Some(b),
                None => scripts.get_mut(&action.kind).and_then(VecDeque::pop_front),
            }
        };
        match next {
            Some(Behave::Out(outcome)) => outcome,
            Some(Behave::Hang) => std::future::pending().await,
            Some(Behave::Panic) => panic!("scripted panic in action {}", action.kind),
            None => ActionOutcome::success(
                json!({"ok": true, "step": ctx.step_id, "echo": action.params}),
            ),
        }
    }
}

#[derive(Default)]
pub struct MapSecrets {
    pub map: Mutex<HashMap<String, String>>,
    pub broken: AtomicBool,
}

#[async_trait]
impl SecretLookup for MapSecrets {
    async fn lookup(&self, reference: &str) -> Result<Option<String>, String> {
        if self.broken.load(Ordering::SeqCst) {
            return Err("keystore locked".into());
        }
        Ok(self.map.lock().unwrap().get(reference).cloned())
    }
}

/// A per-run cost estimate the test sets.
pub struct FixedCost(pub Mutex<Result<Option<f64>, String>>);

impl Default for FixedCost {
    fn default() -> Self {
        Self(Mutex::new(Ok(None)))
    }
}

impl FixedCost {
    pub fn set(&self, estimate: Result<Option<f64>, String>) {
        *self.0.lock().unwrap() = estimate;
    }
}

#[async_trait]
impl RunCostEstimate for FixedCost {
    async fn per_run_high_usd(&self, _workflow: WorkflowId) -> Result<Option<f64>, String> {
        self.0.lock().unwrap().clone()
    }
}

pub fn test_catalog() -> ActionCatalog {
    let c = ActionCatalog::new();
    c.register(ActionSpec::new("test.echo", "Echo the parameters").idempotent(true));
    c.register(ActionSpec::new(
        "test.send",
        "Send something outward (not repeatable)",
    ));
    c.register(ActionSpec::new("test.danger", "Something risky").risk(RiskLevel::High));
    c.register(
        ActionSpec::new("test.strict", "Needs a title")
            .idempotent(true)
            .schema(json!({
                "type": "object", "required": ["title"], "properties": {"title": {"type": "string"}}
            })),
    );
    c
}

/// Everything that outlives a "restart".
#[derive(Clone)]
pub struct Parts {
    pub exec: Arc<Recorder>,
    pub clock: ManualClock,
    pub estop: Arc<AtomicBool>,
    pub secrets: Arc<MapSecrets>,
    pub cost: Arc<FixedCost>,
    pub catalog: ActionCatalog,
    pub config: EngineConfig,
    pub bus: EventBus,
}

impl Parts {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            exec: Arc::new(Recorder::default()),
            clock: ManualClock::new(utc(START)),
            estop: Arc::new(AtomicBool::new(false)),
            secrets: Arc::new(MapSecrets::default()),
            cost: Arc::new(FixedCost::default()),
            catalog: test_catalog(),
            config: EngineConfig::default(),
            bus: EventBus::new(256),
        }
    }

    pub fn service(&self, db: &Db) -> AutomationService {
        AutomationService::builder(db.clone(), self.bus.clone(), self.exec.clone())
            .catalog(self.catalog.clone())
            .secrets(self.secrets.clone())
            .clock(Arc::new(self.clock.clone()))
            .emergency_stop(self.estop.clone())
            .cost_estimate(self.cost.clone())
            .config(self.config.clone())
            .build()
    }
}

pub struct Fx {
    pub db: Db,
    pub svc: AutomationService,
    pub parts: Parts,
}

impl std::ops::Deref for Fx {
    type Target = Parts;
    fn deref(&self) -> &Parts {
        &self.parts
    }
}

impl Fx {
    pub async fn new() -> Self {
        Self::with(Parts::new()).await
    }

    pub async fn with_config(edit: impl FnOnce(&mut EngineConfig)) -> Self {
        let mut parts = Parts::new();
        edit(&mut parts.config);
        Self::with(parts).await
    }

    pub async fn with(parts: Parts) -> Self {
        let db = Db::open_in_memory().await.unwrap();
        Self {
            svc: parts.service(&db),
            db,
            parts,
        }
    }

    pub async fn open(path: &std::path::Path, parts: Parts) -> Self {
        let db = Db::open(path).await.unwrap();
        Self {
            svc: parts.service(&db),
            db,
            parts,
        }
    }

    /// Simulate a process restart on a file database: close everything and reopen.
    pub async fn restart(self, path: &std::path::Path) -> Self {
        let parts = self.parts.clone();
        drop(self.svc);
        self.db.close().await;
        Self::open(path, parts).await
    }

    /// A brand-new service over the same database (fresh in-process state).
    pub fn fresh_service(&mut self) {
        self.svc = self.parts.service(&self.db);
    }

    pub fn now(&self) -> DateTime<Utc> {
        self.clock.now()
    }

    pub fn advance(&self, d: Duration) {
        self.clock.advance(d);
    }

    pub async fn tick(&self) -> TickReport {
        let report = self.svc.tick(self.clock.now()).await.unwrap();
        assert!(
            report.errors.is_empty(),
            "tick reported errors: {:?}",
            report.errors
        );
        report
    }

    pub async fn create(&self, spec: WorkflowSpec) -> Workflow {
        self.svc.create(spec).await.unwrap()
    }

    /// Trigger manually and return the queued run's id.
    pub async fn start(&self, wf: &Workflow, payload: Value) -> WorkflowRunId {
        match self
            .svc
            .trigger_manually(wf.id, payload, Some("tester".into()))
            .await
            .unwrap()
        {
            TriggerOutcome::Started(run) => run.id,
            TriggerOutcome::Skipped(reason) => panic!("trigger was skipped: {reason:?}"),
        }
    }

    pub async fn run(&self, id: WorkflowRunId) -> WorkflowRun {
        self.svc.get_run(id).await.unwrap().run
    }

    pub async fn status(&self, id: WorkflowRunId) -> RunStatus {
        self.run(id).await.status
    }

    pub async fn step(&self, id: WorkflowRunId, step: &str) -> StepRun {
        self.svc
            .get_run(id)
            .await
            .unwrap()
            .steps
            .into_iter()
            .find(|s| s.step_id == step)
            .unwrap_or_else(|| panic!("no record for step {step}"))
    }

    pub async fn runs_of(&self, wf: &Workflow) -> Vec<WorkflowRun> {
        self.svc
            .list_runs(&RunFilter {
                workflow: Some(wf.id),
                limit: 500,
                ..RunFilter::default()
            })
            .await
            .unwrap()
            .items
    }

    /// An event stamped with the test clock.
    pub fn event(&self, kind: EventKind, payload: Value) -> Event {
        Event {
            id: EventId::new(),
            kind,
            at: self.clock.now(),
            summary: format!("{kind:?}"),
            payload,
        }
    }
}

pub fn echo(id: &str, params: Value) -> Step {
    Step::action(id, "test.echo", params)
}

pub fn manual(name: &str, steps: Vec<Step>) -> WorkflowSpec {
    let mut spec = WorkflowSpec::new(name, Trigger::Manual, steps);
    // Exact backoff times in tests.
    spec.retry.jitter = 0.0;
    spec
}

/// Drain everything currently on a bus subscription.
pub fn drain(rx: &mut tokio::sync::broadcast::Receiver<Event>) -> Vec<Event> {
    let mut out = Vec::new();
    while let Ok(e) = rx.try_recv() {
        out.push(e);
    }
    out
}

/// Wait (in real time) until `check` holds.
pub async fn eventually(what: &str, mut check: impl AsyncFnMut() -> bool) {
    for _ in 0..400 {
        if check().await {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("timed out waiting for: {what}");
}
