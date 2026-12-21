//! Model switching, handover and recovery tests.
//!
//! A scripted `ModelClient` stands in for the router and providers, so every
//! limit, outage and crash here is simulated deterministically and costs nothing.

use aai_core::id::{AccountId, EmployeeId, RunId};
use aai_core::{EventBus, EventKind};
use aai_gateway::{
    CallContext, ChatRequest, ChatResponse, ContentPart, Message, Role, StopReason, ToolSpec, Usage,
};
use aai_runtime::*;
use aai_storage::Db;
use async_trait::async_trait;
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

// ---- scripted models --------------------------------------------------------

#[derive(Clone)]
enum Step {
    Say(&'static str),
    Call(&'static str, &'static str, Value),
    Calls(Vec<(&'static str, &'static str, Value)>),
    Fail(FailureKind, &'static str),
}

struct FakeModel {
    reference: ModelRef,
    tools: bool,
    script: VecDeque<Step>,
    /// Fails every call with this, regardless of script.
    down: Option<(FailureKind, &'static str)>,
}

#[derive(Default)]
struct Fake {
    models: Mutex<Vec<FakeModel>>,
    calls: Mutex<Vec<(String, ChatRequest)>>,
}

impl Fake {
    fn add(
        &self,
        provider: &str,
        model: &str,
        window: Option<u32>,
        tools: bool,
        script: Vec<Step>,
    ) -> ModelRef {
        let reference = ModelRef {
            account_id: AccountId::new(),
            model_id: model.into(),
            provider: provider.into(),
            context_window: window,
        };
        self.models.lock().push(FakeModel {
            reference: reference.clone(),
            tools,
            script: script.into(),
            down: None,
        });
        reference
    }
    fn set_down(&self, model: &str, down: Option<(FailureKind, &'static str)>) {
        self.models
            .lock()
            .iter_mut()
            .find(|m| m.reference.model_id == model)
            .unwrap()
            .down = down;
    }
    fn requests_to(&self, model: &str) -> Vec<ChatRequest> {
        self.calls
            .lock()
            .iter()
            .filter(|(m, _)| m == model)
            .map(|(_, r)| r.clone())
            .collect()
    }
}

#[async_trait]
impl ModelClient for Fake {
    async fn select(
        &self,
        needs: &ModelNeeds,
        estimated_tokens: u32,
        exclude: &[ModelRef],
    ) -> Result<ModelRef, ModelFailure> {
        self.models
            .lock()
            .iter()
            .find(|m| {
                !exclude.contains(&m.reference)
                    && (!needs.tools || m.tools)
                    // A replacement only needs room for the instructions; the runtime trims the transcript.
                    && m.reference.context_window.is_none_or(|w| w >= 1_000.min(estimated_tokens))
            })
            .map(|m| m.reference.clone())
            .ok_or_else(|| {
                ModelFailure::new(
                    FailureKind::NoRoute,
                    "no_route",
                    "no available model satisfies the requirements",
                )
            })
    }

    async fn call(
        &self,
        model: &ModelRef,
        req: &ChatRequest,
        _ctx: &CallContext,
    ) -> Result<ChatResponse, ModelFailure> {
        self.calls
            .lock()
            .push((model.model_id.clone(), req.clone()));
        let step = {
            let mut models = self.models.lock();
            // A model that no longer exists (e.g. its account was removed while the
            // application was closed) behaves like an unavailable account.
            let Some(m) = models.iter_mut().find(|m| m.reference == *model) else {
                return Err(ModelFailure::new(
                    FailureKind::AccountUnavailable,
                    "account_missing",
                    "account is no longer connected",
                ));
            };
            if let Some((kind, code)) = m.down {
                Step::Fail(kind, code)
            } else {
                m.script.pop_front().unwrap_or(Step::Say("Done."))
            }
        };
        let content = match step {
            Step::Fail(kind, code) => {
                return Err(ModelFailure::new(
                    kind,
                    code,
                    format!("{code} on {}", model.model_id),
                ));
            }
            Step::Say(t) => vec![ContentPart::Text { text: t.into() }],
            Step::Call(id, name, args) => vec![ContentPart::ToolCall {
                id: id.into(),
                name: name.into(),
                arguments: args,
            }],
            Step::Calls(cs) => cs
                .into_iter()
                .map(|(id, name, args)| ContentPart::ToolCall {
                    id: id.into(),
                    name: name.into(),
                    arguments: args,
                })
                .collect(),
        };
        let stop = if content
            .iter()
            .any(|c| matches!(c, ContentPart::ToolCall { .. }))
        {
            StopReason::ToolUse
        } else {
            StopReason::EndTurn
        };
        Ok(ChatResponse {
            model: model.model_id.clone(),
            message: Message {
                role: Role::Assistant,
                content,
            },
            stop_reason: stop,
            usage: Usage {
                input_tokens: Some(req.estimate_tokens()),
                output_tokens: Some(10),
                ..Default::default()
            },
        })
    }
}

// ---- scripted tools ---------------------------------------------------------

#[derive(Default)]
struct Tools {
    executed: Mutex<Vec<(String, Value)>>,
    /// When set, `write_file` never returns (simulates a crash mid-operation).
    hang_writes: AtomicBool,
    hung: AtomicUsize,
    /// When set, `read_file` is exempt from the loop breaker (a polling tool).
    reads_exempt: AtomicBool,
}

impl Tools {
    fn count(&self, tool: &str) -> usize {
        self.executed
            .lock()
            .iter()
            .filter(|(t, _)| t == tool)
            .count()
    }
}

#[async_trait]
impl ToolExecutor for Tools {
    fn specs(&self, _run: &Run) -> Vec<ToolSpec> {
        ["read_file", "write_file", "publish"]
            .iter()
            .map(|n| ToolSpec {
                name: (*n).into(),
                description: String::new(),
                input_schema: json!({"type": "object"}),
            })
            .collect()
    }
    fn effect(&self, tool: &str) -> ToolEffect {
        match tool {
            "read_file" => ToolEffect::Read,
            "write_file" => ToolEffect::Write,
            _ => ToolEffect::External,
        }
    }
    fn repeat_exempt(&self, tool: &str) -> bool {
        tool == "read_file" && self.reads_exempt.load(Ordering::SeqCst)
    }
    async fn execute(&self, _run: &Run, tool: &str, arguments: &Value) -> ToolOutput {
        if tool == "write_file" && self.hang_writes.load(Ordering::SeqCst) {
            self.hung.fetch_add(1, Ordering::SeqCst);
            std::future::pending::<()>().await;
        }
        self.executed
            .lock()
            .push((tool.to_string(), arguments.clone()));
        match tool {
            "read_file" => ToolOutput::ok("fn main() {}"),
            "write_file" => ToolOutput {
                content: "written".into(),
                is_error: false,
                files_modified: vec![arguments["path"].as_str().unwrap_or("?").to_string()],
                held_for_approval: None,
                cancelled: false,
                masked_arguments: None,
            },
            "publish" => ToolOutput::ok("published v1.0.0"),
            _ => ToolOutput::error("unknown tool"),
        }
    }
}

// ---- harness ----------------------------------------------------------------

struct Rig {
    engine: Engine,
    fake: Arc<Fake>,
    tools: Arc<Tools>,
    bus: EventBus,
    paused: Arc<AtomicBool>,
}

fn rig_on(db: &Db, fake: Arc<Fake>, tools: Arc<Tools>, cfg: EngineConfig) -> Rig {
    let bus = EventBus::new(4096);
    let paused = Arc::new(AtomicBool::new(false));
    let p = paused.clone();
    let control = move |_: &Run| {
        p.load(Ordering::SeqCst)
            .then(|| "paused by owner".to_string())
    };
    let engine = Engine::new(
        db,
        bus.clone(),
        fake.clone(),
        tools.clone(),
        Arc::new(control),
        cfg,
    );
    Rig {
        engine,
        fake,
        tools,
        bus,
        paused,
    }
}

async fn rig() -> (Rig, Db) {
    let db = Db::open_in_memory().await.unwrap();
    (
        rig_on(
            &db,
            Arc::new(Fake::default()),
            Arc::new(Tools::default()),
            EngineConfig::default(),
        ),
        db,
    )
}

fn start(objective: &str) -> StartRun {
    StartRun {
        employee_id: EmployeeId::new(),
        company_id: None,
        task_id: None,
        objective: objective.into(),
        identity: AgentIdentity {
            name: "Ada".into(),
            title: "Rust Developer".into(),
            instructions: "Be precise.".into(),
        },
        needs: ModelNeeds {
            tools: true,
            ..Default::default()
        },
    }
}

fn progress(id: &'static str, completed: &str, decision: &str, next: &str) -> Step {
    Step::Call(
        id,
        "record_progress",
        json!({"activity": "coding", "completed": [completed], "decisions": [decision], "next_action": next}),
    )
}

fn kinds(rx: &mut tokio::sync::broadcast::Receiver<aai_core::Event>) -> Vec<EventKind> {
    let mut out = vec![];
    while let Ok(e) = rx.try_recv() {
        out.push(e.kind);
    }
    out
}

mod control;
mod loops;
mod providers;
mod recovery;
mod waiting;
