//! The device's side: doing a peer's task with the device's own models.

use super::{REMOTE_TASK_KIND, RemoteTaskPayload};
use aai_bridge::app::{LeasedTask, TaskContext, TaskExecutor};
use aai_bridge::protocol::{LeaseOffer, TaskOutcome};
use aai_core::EventBus;
use aai_core::id::{EmployeeId, RunId};
use aai_runtime::{
    AgentIdentity, AgentStatus, Engine, EngineConfig, ModelClient, ModelNeeds, NoTools, Run,
    StartRun,
};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

// ---------------------------------------------------------------------------
// Device side
// ---------------------------------------------------------------------------

/// The employee id under which a device records the runs it does for a
/// peer. It names no employee of the device's own organisation.
pub const REMOTE_WORK_EMPLOYEE: EmployeeId =
    EmployeeId(Uuid::from_u128(0x6161_692d_6272_8964_8765_2d77_6f72_6b00));

type Cancels = Arc<Mutex<HashMap<RunId, aai_bridge::app::CancelSignal>>>;

/// The device's Bridge `TaskExecutor`: tasks from the paired hub become
/// tool-less agent runs on this device's own models. See the module
/// documentation.
#[derive(Clone)]
pub struct RemoteTaskExecutor {
    engine: Engine,
    models: Arc<dyn ModelClient>,
    emergency_stop: Arc<AtomicBool>,
    cancels: Cancels,
}

impl RemoteTaskExecutor {
    /// `models` are this device's own (normally its [`crate::RoutedModels`]);
    /// `emergency_stop` is this device's own emergency-stop flag.
    pub fn new(
        db: &aai_storage::Db,
        bus: EventBus,
        models: Arc<dyn ModelClient>,
        emergency_stop: Arc<AtomicBool>,
    ) -> Self {
        let cancels: Cancels = Arc::default();
        let control = {
            let cancels = cancels.clone();
            let stop = emergency_stop.clone();
            move |run: &Run| {
                if stop.load(Ordering::SeqCst) {
                    return Some("the emergency stop is engaged on this device".to_string());
                }
                let cancelled = cancels
                    .lock()
                    .ok()
                    .and_then(|c| c.get(&run.id).map(|s| s.is_cancelled()))
                    .unwrap_or(false);
                cancelled.then(|| "the hub took the task back".to_string())
            }
        };
        let engine = Engine::new(
            db,
            bus,
            models.clone(),
            // No tools: a peer's task can use this device's models and nothing else.
            Arc::new(NoTools),
            Arc::new(control),
            EngineConfig::default(),
        );
        Self {
            engine,
            models,
            emergency_stop,
            cancels,
        }
    }

    fn needs(payload: &RemoteTaskPayload) -> ModelNeeds {
        ModelNeeds {
            tools: false,
            vision: false,
            task_kind: payload.task_kind.clone(),
            policy: Value::Null,
        }
    }

    fn parse(payload: &Value) -> Result<RemoteTaskPayload, String> {
        let parsed: RemoteTaskPayload = serde_json::from_value(payload.clone())
            .map_err(|e| format!("not an AmericanAI task: {e}"))?;
        if parsed.kind != REMOTE_TASK_KIND {
            return Err(format!("unsupported task kind {:?}", parsed.kind));
        }
        Ok(parsed)
    }

    fn register(&self, run: RunId, signal: aai_bridge::app::CancelSignal) {
        if let Ok(mut c) = self.cancels.lock() {
            c.insert(run, signal);
        }
    }

    fn unregister(&self, run: RunId) {
        if let Ok(mut c) = self.cancels.lock() {
            c.remove(&run);
        }
    }

    /// Leave a run that was abandoned mid-step as paused, not "working".
    async fn mark_stopped(&self, run: RunId, reason: &str) {
        let store = self.engine.store();
        match store.get(run).await {
            Ok(mut r) if !r.status.is_terminal() => {
                r.status = AgentStatus::Paused;
                r.state.status_reason = Some(reason.to_string());
                if let Err(e) = store.save(&mut r).await {
                    tracing::warn!(%run, error = %e, "could not record a stopped remote run");
                }
            }
            Ok(_) => {}
            Err(e) => tracing::warn!(%run, error = %e, "could not read a stopped remote run"),
        }
    }
}

fn canceled_because(reason: impl Into<String>) -> TaskOutcome {
    TaskOutcome {
        error: Some(reason.into()),
        ..TaskOutcome::canceled()
    }
}

#[async_trait]
impl TaskExecutor for RemoteTaskExecutor {
    async fn can_accept(&self, offer: &LeaseOffer) -> Result<(), String> {
        let payload = Self::parse(&offer.payload)?;
        if self.emergency_stop.load(Ordering::SeqCst) {
            return Err("the emergency stop is engaged on this device".into());
        }
        self.models
            .select(&Self::needs(&payload), 0, &[])
            .await
            .map(|_| ())
            .map_err(|f| format!("no model on this device can do this task: {}", f.message))
    }

    async fn execute(&self, task: LeasedTask, ctx: TaskContext) -> TaskOutcome {
        let payload = match Self::parse(&task.payload) {
            Ok(p) => p,
            Err(e) => return TaskOutcome::failed(e),
        };
        if self.emergency_stop.load(Ordering::SeqCst) {
            return canceled_because("the emergency stop is engaged on this device");
        }
        let run = match self
            .engine
            .start(StartRun {
                employee_id: REMOTE_WORK_EMPLOYEE,
                company_id: None,
                task_id: None,
                objective: payload.objective(),
                identity: AgentIdentity {
                    name: payload.employee.name.clone(),
                    title: payload.employee.title.clone(),
                    instructions: payload.employee.instructions.clone(),
                },
                needs: Self::needs(&payload),
            })
            .await
        {
            Ok(run) => run,
            Err(e) => return canceled_because(format!("the device could not start the work: {e}")),
        };
        self.register(run.id, ctx.cancel_signal());
        ctx.status("WORKING").await;
        let mut cancel = ctx.cancel_signal();
        let ran = tokio::select! {
            ran = self.engine.run(run.id) => Some(ran),
            _ = cancel.cancelled() => None,
        };
        self.unregister(run.id);
        let report = match ran {
            None => {
                self.mark_stopped(run.id, "the hub took the task back")
                    .await;
                return TaskOutcome::canceled();
            }
            Some(Err(e)) => return canceled_because(format!("the device's run failed: {e}")),
            Some(Ok(report)) => report,
        };
        let run = report.run;
        let reason = run.state.status_reason.clone().unwrap_or_default();
        match run.status {
            AgentStatus::Completed => TaskOutcome::completed(json!({
                "summary": run.state.result.clone().unwrap_or_default(),
                "model": run.state.current_model.as_ref().map(|m| m.model_id.clone()),
                "steps": run.state.steps,
                "input_tokens": run.state.input_tokens,
                "output_tokens": run.state.output_tokens,
            })),
            AgentStatus::Failed => TaskOutcome::failed(if reason.is_empty() {
                "the run failed".to_string()
            } else {
                reason
            }),
            AgentStatus::WaitingForResources => {
                canceled_because(format!("no model on the device is available now: {reason}"))
            }
            _ if ctx.is_cancelled() => TaskOutcome::canceled(),
            _ => canceled_because(if reason.is_empty() {
                format!("the device's run stopped ({:?})", run.status)
            } else {
                reason
            }),
        }
    }
}
