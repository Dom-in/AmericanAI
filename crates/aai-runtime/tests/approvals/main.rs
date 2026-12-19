//! Tool calls held for a person's approval, provider retry-after, and the
//! SQL status filter.

use aai_core::EventBus;
use aai_core::id::{AccountId, EmployeeId};
use aai_gateway::{
    CallContext, ChatRequest, ChatResponse, ContentPart, Message, Role, StopReason, ToolSpec, Usage,
};
use aai_runtime::*;
use aai_storage::Db;
use async_trait::async_trait;
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

enum Reply {
    Calls(Vec<(&'static str, &'static str)>),
    Say(&'static str),
    Fail(ModelFailure),
}

#[derive(Default)]
struct Model {
    script: Mutex<VecDeque<Reply>>,
    requests: Mutex<Vec<ChatRequest>>,
}

fn model_ref() -> ModelRef {
    static ACCOUNT: std::sync::OnceLock<AccountId> = std::sync::OnceLock::new();
    ModelRef {
        account_id: *ACCOUNT.get_or_init(AccountId::new),
        model_id: "m".into(),
        provider: "Test".into(),
        context_window: None,
    }
}

#[async_trait]
impl ModelClient for Model {
    async fn select(
        &self,
        _needs: &ModelNeeds,
        _estimated: u32,
        exclude: &[ModelRef],
    ) -> Result<ModelRef, ModelFailure> {
        if exclude.contains(&model_ref()) {
            return Err(ModelFailure::new(
                FailureKind::NoRoute,
                "no_route",
                "no other model",
            ));
        }
        Ok(model_ref())
    }

    async fn call(
        &self,
        model: &ModelRef,
        req: &ChatRequest,
        _ctx: &CallContext,
    ) -> Result<ChatResponse, ModelFailure> {
        self.requests.lock().push(req.clone());
        let content = match self
            .script
            .lock()
            .pop_front()
            .unwrap_or(Reply::Say("Done."))
        {
            Reply::Fail(f) => return Err(f),
            Reply::Say(t) => vec![ContentPart::Text { text: t.into() }],
            Reply::Calls(cs) => cs
                .into_iter()
                .map(|(id, name)| ContentPart::ToolCall {
                    id: id.into(),
                    name: name.into(),
                    arguments: json!({}),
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
                input_tokens: Some(1),
                output_tokens: Some(1),
                ..Default::default()
            },
        })
    }
}

/// `deploy` is always held for approval `appr-1`; `read_file` runs.
#[derive(Default)]
struct Tools {
    executed: Mutex<Vec<String>>,
    /// What the approval store would say, for the fallback path.
    known: Mutex<Option<ApprovalResolution>>,
    lookups: Mutex<usize>,
}

impl Tools {
    fn count(&self, tool: &str) -> usize {
        self.executed.lock().iter().filter(|t| *t == tool).count()
    }
}

#[async_trait]
impl ToolExecutor for Tools {
    fn specs(&self, _run: &Run) -> Vec<ToolSpec> {
        ["read_file", "deploy"]
            .iter()
            .map(|n| ToolSpec {
                name: (*n).into(),
                description: String::new(),
                input_schema: json!({"type": "object"}),
            })
            .collect()
    }
    fn effect(&self, tool: &str) -> ToolEffect {
        if tool == "read_file" {
            ToolEffect::Read
        } else {
            ToolEffect::External
        }
    }
    async fn execute(&self, _run: &Run, tool: &str, _args: &Value) -> ToolOutput {
        self.executed.lock().push(tool.to_string());
        match tool {
            "deploy" => ToolOutput::held("APPROVAL PENDING: deploying needs a person", "appr-1"),
            "read_file" => ToolOutput::ok("fn main() {}"),
            _ => ToolOutput::error("unknown tool"),
        }
    }
    async fn approval_resolution(
        &self,
        _run: &Run,
        approval_id: &str,
    ) -> Option<ApprovalResolution> {
        assert_eq!(approval_id, "appr-1");
        *self.lookups.lock() += 1;
        self.known.lock().clone()
    }
}

struct Rig {
    engine: Engine,
    model: Arc<Model>,
    tools: Arc<Tools>,
    db: Db,
}

async fn rig(script: Vec<Reply>) -> Rig {
    let db = Db::open_in_memory().await.unwrap();
    let model = Arc::new(Model::default());
    model.script.lock().extend(script);
    let tools = Arc::new(Tools::default());
    let engine = Engine::new(
        &db,
        EventBus::new(1024),
        model.clone(),
        tools.clone(),
        Arc::new(|_: &Run| None::<String>),
        EngineConfig::default(),
    );
    Rig {
        engine,
        model,
        tools,
        db,
    }
}

fn start() -> StartRun {
    StartRun {
        employee_id: EmployeeId::new(),
        company_id: None,
        task_id: None,
        objective: "Ship the release".into(),
        identity: AgentIdentity {
            name: "Ada".into(),
            title: "Engineer".into(),
            instructions: String::new(),
        },
        needs: ModelNeeds {
            tools: true,
            ..Default::default()
        },
    }
}

/// Every tool result the model was shown in a request, as text.
fn results(req: &ChatRequest) -> Vec<(String, String)> {
    req.messages
        .iter()
        .flat_map(|m| &m.content)
        .filter_map(|p| match p {
            ContentPart::ToolResult {
                call_id, content, ..
            } => Some((call_id.clone(), format!("{content:?}"))),
            _ => None,
        })
        .collect()
}

async fn held_run(r: &Rig) -> Run {
    let run = r.engine.start(start()).await.unwrap();
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::WaitingForApproval);
    rep.run
}

mod held;
mod listing;
