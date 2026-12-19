//! The request-shaping hook: the engine sends the shaper's view and request,
//! answers the shaper's own tools without the executor, and never rewrites
//! the stored transcript.

use aai_core::EventBus;
use aai_core::id::{AccountId, EmployeeId};
use aai_gateway::{
    BreakpointAt, CallContext, ChatRequest, ChatResponse, ContentPart, Message, Role, StopReason,
    ToolSpec, Usage,
};
use aai_runtime::*;
use aai_storage::Db;
use async_trait::async_trait;
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::Arc;

const BIG: usize = 5_000;

/// Calls `read`, then the shaper's `fetch_more`, then finishes. Keeps every
/// request it was sent.
#[derive(Default)]
struct Model {
    script: Mutex<VecDeque<(&'static str, &'static str)>>,
    seen: Mutex<Vec<ChatRequest>>,
    /// The next tool-calling reply stops at its output limit.
    cut_next: Mutex<bool>,
}

#[async_trait]
impl ModelClient for Model {
    async fn select(
        &self,
        _: &ModelNeeds,
        _: u32,
        _: &[ModelRef],
    ) -> Result<ModelRef, ModelFailure> {
        Ok(ModelRef {
            account_id: AccountId::new(),
            model_id: "m".into(),
            provider: "Test".into(),
            context_window: None,
        })
    }

    async fn call(
        &self,
        model: &ModelRef,
        req: &ChatRequest,
        _: &CallContext,
    ) -> Result<ChatResponse, ModelFailure> {
        self.seen.lock().push(req.clone());
        let content = match self.script.lock().pop_front() {
            Some((id, name)) => vec![ContentPart::ToolCall {
                id: id.into(),
                name: name.into(),
                arguments: json!({}),
            }],
            None => vec![ContentPart::Text {
                text: "Done.".into(),
            }],
        };
        let stop = if matches!(content[0], ContentPart::ToolCall { .. }) {
            if std::mem::take(&mut *self.cut_next.lock()) {
                StopReason::MaxTokens
            } else {
                StopReason::ToolUse
            }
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
            usage: Usage::default(),
        })
    }
}

struct Tools {
    executed: Mutex<Vec<String>>,
}

#[async_trait]
impl ToolExecutor for Tools {
    fn specs(&self, _: &Run) -> Vec<ToolSpec> {
        vec![ToolSpec {
            name: "read".into(),
            description: String::new(),
            input_schema: json!({"type": "object"}),
        }]
    }
    fn effect(&self, _: &str) -> ToolEffect {
        ToolEffect::Read
    }
    async fn execute(&self, _: &Run, tool: &str, _: &Value) -> ToolOutput {
        self.executed.lock().push(tool.into());
        ToolOutput::ok("x".repeat(BIG))
    }
}

/// Cuts tool results to 10 bytes, offers `fetch_more`, marks the system
/// prompt for caching.
struct Shaper;

impl RequestShaper for Shaper {
    fn transcript(&self, _: &Run, t: &[Message]) -> Vec<Message> {
        t.iter()
            .map(|m| {
                let mut m = m.clone();
                for p in &mut m.content {
                    if let ContentPart::ToolResult { content, .. } = p {
                        content.truncate(10);
                    }
                }
                m
            })
            .collect()
    }
    fn request(&self, _: &Run, _: &[Message], mut req: ChatRequest) -> ChatRequest {
        req.cache_breakpoints = vec![BreakpointAt::System];
        req
    }
    fn runtime_tools(&self, _: &Run) -> Vec<ToolSpec> {
        vec![ToolSpec {
            name: "fetch_more".into(),
            description: String::new(),
            input_schema: json!({"type": "object"}),
        }]
    }
    fn answer(&self, _: &Run, t: &[Message], tool: &str, _: &Value) -> Option<String> {
        (tool == "fetch_more").then(|| format!("{} stored messages", t.len()))
    }
}

#[tokio::test]
async fn the_engine_sends_the_shaped_request_and_keeps_the_full_record() {
    let db = Db::open_in_memory().await.unwrap();
    let model = Arc::new(Model::default());
    model
        .script
        .lock()
        .extend([("c1", "read"), ("c2", "fetch_more")]);
    let tools = Arc::new(Tools {
        executed: Mutex::new(vec![]),
    });
    let engine = Engine::new(
        &db,
        EventBus::new(64),
        model.clone(),
        tools.clone(),
        Arc::new(|_: &Run| None),
        EngineConfig::default(),
    )
    .with_shaper(Arc::new(Shaper));
    let run = engine
        .start(StartRun {
            employee_id: EmployeeId::new(),
            company_id: None,
            task_id: None,
            objective: "Read it".into(),
            identity: AgentIdentity::default(),
            needs: ModelNeeds {
                tools: true,
                ..Default::default()
            },
        })
        .await
        .unwrap();
    let rep = engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Completed);

    // The shaper's tool was answered by the engine, not the executor.
    assert_eq!(*tools.executed.lock(), vec!["read".to_string()]);
    let seen = model.seen.lock().clone();
    assert!(seen[0].tools.iter().any(|t| t.name == "fetch_more"));
    assert!(
        seen.iter()
            .all(|r| r.cache_breakpoints == vec![BreakpointAt::System])
    );
    // What was sent was cut; what is stored is whole.
    let sent_result = |r: &ChatRequest| {
        r.messages
            .iter()
            .flat_map(|m| &m.content)
            .find_map(|p| match p {
                ContentPart::ToolResult {
                    call_id, content, ..
                } if call_id == "c1" => Some(content.len()),
                _ => None,
            })
    };
    assert_eq!(sent_result(&seen[1]), Some(10));
    let stored = engine.store().messages(run.id).await.unwrap();
    let full = stored
        .iter()
        .flat_map(|m| &m.content)
        .find_map(|p| match p {
            ContentPart::ToolResult {
                call_id, content, ..
            } if call_id == "c1" => Some(content.len()),
            _ => None,
        });
    assert_eq!(full, Some(BIG));
    let answer = stored
        .iter()
        .flat_map(|m| &m.content)
        .find_map(|p| match p {
            ContentPart::ToolResult {
                call_id,
                content,
                is_error,
            } if call_id == "c2" => Some((content.clone(), *is_error)),
            _ => None,
        });
    assert_eq!(answer, Some(("4 stored messages".to_string(), false)));
}

#[tokio::test]
async fn tool_calls_of_a_cut_off_reply_are_not_run() {
    let db = Db::open_in_memory().await.unwrap();
    let model = Arc::new(Model::default());
    model.script.lock().extend([("c1", "read"), ("c2", "read")]);
    *model.cut_next.lock() = true;
    let tools = Arc::new(Tools {
        executed: Mutex::new(vec![]),
    });
    let engine = Engine::new(
        &db,
        EventBus::new(64),
        model.clone(),
        tools.clone(),
        Arc::new(|_: &Run| None),
        EngineConfig::default(),
    );
    let run = engine
        .start(StartRun {
            employee_id: EmployeeId::new(),
            company_id: None,
            task_id: None,
            objective: "Read it".into(),
            identity: AgentIdentity::default(),
            needs: ModelNeeds {
                tools: true,
                ..Default::default()
            },
        })
        .await
        .unwrap();
    let rep = engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Completed);
    // Only the second, complete call ran.
    assert_eq!(*tools.executed.lock(), vec!["read".to_string()]);
    let stored = engine.store().messages(run.id).await.unwrap();
    let result = |id: &str| {
        stored
            .iter()
            .flat_map(|m| &m.content)
            .find_map(|p| match p {
                ContentPart::ToolResult {
                    call_id,
                    content,
                    is_error,
                } if call_id == id => Some((content.clone(), *is_error)),
                _ => None,
            })
            .unwrap()
    };
    let (text, is_error) = result("c1");
    assert!(is_error && text.starts_with("Not run: your reply reached its output limit"));
    assert_eq!(result("c2").0.len(), BIG);
    // The model was told before it was asked again.
    assert_eq!(model.seen.lock().len(), 3);
}
