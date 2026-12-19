//! A tool call cancelled while it runs (emergency stop, or Stop on the run)
//! is recorded as cancelled, and the run pauses instead of carrying on.

use aai_core::EventBus;
use aai_core::id::{AccountId, EmployeeId};
use aai_gateway::{
    CallContext, ChatRequest, ChatResponse, ContentPart, Message, Role, StopReason, ToolSpec, Usage,
};
use aai_runtime::*;
use aai_storage::Db;
use aai_tools::CancellationToken;
use async_trait::async_trait;
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

#[derive(Default)]
struct Model {
    script: Mutex<VecDeque<Vec<(&'static str, &'static str)>>>,
}

fn model_ref() -> ModelRef {
    ModelRef {
        account_id: AccountId::new(),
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
        _exclude: &[ModelRef],
    ) -> Result<ModelRef, ModelFailure> {
        Ok(model_ref())
    }

    async fn call(
        &self,
        model: &ModelRef,
        _req: &ChatRequest,
        _ctx: &CallContext,
    ) -> Result<ChatResponse, ModelFailure> {
        let (content, stop) = match self.script.lock().pop_front() {
            Some(calls) => (
                calls
                    .into_iter()
                    .map(|(id, name)| ContentPart::ToolCall {
                        id: id.into(),
                        name: name.into(),
                        arguments: json!({}),
                    })
                    .collect(),
                StopReason::ToolUse,
            ),
            None => (
                vec![ContentPart::Text {
                    text: "Done.".into(),
                }],
                StopReason::EndTurn,
            ),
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

/// `long` runs until its token is cancelled (as the tool registry does with a
/// real call); `write` returns at once.
struct Tools {
    token: Mutex<CancellationToken>,
    started: tokio::sync::Notify,
    executed: Mutex<Vec<String>>,
}

#[async_trait]
impl ToolExecutor for Tools {
    fn specs(&self, _run: &Run) -> Vec<ToolSpec> {
        ["long", "write"]
            .iter()
            .map(|n| ToolSpec {
                name: (*n).into(),
                description: String::new(),
                input_schema: json!({"type": "object"}),
            })
            .collect()
    }
    fn effect(&self, _tool: &str) -> ToolEffect {
        ToolEffect::Write
    }
    async fn execute(&self, _run: &Run, tool: &str, _args: &Value) -> ToolOutput {
        self.executed.lock().push(tool.to_string());
        if tool == "long" {
            let token = self.token.lock().clone();
            self.started.notify_one();
            tokio::select! {
                _ = token.cancelled() => return ToolOutput::cancelled("CANCELLED: long was stopped"),
                _ = tokio::time::sleep(Duration::from_secs(600)) => return ToolOutput::ok("finished"),
            }
        }
        ToolOutput::ok("written")
    }
}

struct Rig {
    engine: Engine,
    tools: Arc<Tools>,
    paused: Arc<AtomicBool>,
}

fn rig(db: &Db, script: Vec<Vec<(&'static str, &'static str)>>) -> Rig {
    let model = Arc::new(Model::default());
    model.script.lock().extend(script);
    let tools = Arc::new(Tools {
        token: Mutex::new(CancellationToken::new()),
        started: tokio::sync::Notify::new(),
        executed: Mutex::new(vec![]),
    });
    let paused = Arc::new(AtomicBool::new(false));
    let flag = paused.clone();
    let engine = Engine::new(
        db,
        EventBus::new(1024),
        model,
        tools.clone(),
        Arc::new(move |_: &Run| {
            flag.load(Ordering::SeqCst)
                .then(|| "emergency stop is engaged".to_string())
        }),
        EngineConfig::default(),
    );
    Rig {
        engine,
        tools,
        paused,
    }
}

fn start() -> StartRun {
    StartRun {
        employee_id: EmployeeId::new(),
        company_id: None,
        task_id: None,
        objective: "Build it".into(),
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

/// Start the run, wait until `long` is running, then cancel it (and set the
/// pause flag first when `pause` is set, as the emergency stop does).
async fn cancel_while_running(r: &Rig, pause: bool) -> RunReport {
    let run = r.engine.start(start()).await.unwrap();
    let engine = r.engine.clone();
    let task = tokio::spawn(async move { engine.run(run.id).await });
    tokio::time::timeout(Duration::from_secs(10), r.tools.started.notified())
        .await
        .expect("the long call started");
    if pause {
        r.paused.store(true, Ordering::SeqCst);
    }
    r.tools.token.lock().cancel();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .expect("the run ends promptly once the call is cancelled")
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn emergency_stop_cancels_the_running_call_and_pauses_the_run() {
    let db = Db::open_in_memory().await.unwrap();
    let r = rig(&db, vec![vec![("c1", "long"), ("c2", "write")]]);
    let rep = cancel_while_running(&r, true).await;

    assert_eq!(rep.run.status, AgentStatus::Paused);
    assert_eq!(
        rep.run.state.status_reason.as_deref(),
        Some("emergency stop is engaged")
    );
    let exec = r
        .engine
        .store()
        .execution(rep.run.id, "c1")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        exec.status,
        ExecutionStatus::Cancelled,
        "not recorded as success"
    );
    assert!(
        exec.result
            .as_ref()
            .is_some_and(|o| o.cancelled && o.is_error)
    );
    // The rest of the model's plan did not go ahead.
    assert_eq!(*r.tools.executed.lock(), vec!["long".to_string()]);
    // The model will be told the call was cancelled, and the handover warns
    // that it may have partly taken effect.
    let transcript = r.engine.store().messages(rep.run.id).await.unwrap();
    assert!(transcript.iter().flat_map(|m| &m.content).any(|p| matches!(
        p,
        ContentPart::ToolResult { call_id, content, is_error: true } if call_id == "c1" && content.contains("CANCELLED")
    )));
    let handovers = r.engine.store().handovers(rep.run.id).await.unwrap();
    let last = handovers.last().expect("a handover report on pause");
    assert!(
        last.uncertain_operations.iter().any(|o| o.contains("long")),
        "{:?}",
        last.uncertain_operations
    );
}

#[tokio::test]
async fn a_cancelled_call_pauses_the_run_even_without_a_pause_signal() {
    let db = Db::open_in_memory().await.unwrap();
    let r = rig(&db, vec![vec![("c1", "long"), ("c2", "write")]]);
    let rep = cancel_while_running(&r, false).await;
    assert_eq!(rep.run.status, AgentStatus::Paused);
    assert!(
        rep.run
            .state
            .status_reason
            .as_deref()
            .unwrap()
            .contains("cancelled")
    );
    assert_eq!(*r.tools.executed.lock(), vec!["long".to_string()]);
}

#[tokio::test]
async fn a_resumed_run_does_not_rerun_the_cancelled_call() {
    let db = Db::open_in_memory().await.unwrap();
    let r = rig(&db, vec![vec![("c1", "long"), ("c2", "write")]]);
    let rep = cancel_while_running(&r, true).await;
    r.paused.store(false, Ordering::SeqCst);
    let rep = r.engine.run(rep.run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Completed);
    assert_eq!(
        *r.tools.executed.lock(),
        vec!["long".to_string(), "write".to_string()]
    );
    let exec = r
        .engine
        .store()
        .execution(rep.run.id, "c1")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(exec.status, ExecutionStatus::Cancelled);
}
