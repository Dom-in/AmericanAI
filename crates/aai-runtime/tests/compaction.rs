//! "Compact now": a run's older messages are sent as a summary from the next
//! request on, asked for between or during steps, without a model call and
//! without changing the stored transcript.

use aai_core::EventBus;
use aai_core::id::{AccountId, EmployeeId, RunId};
use aai_gateway::{
    CallContext, ChatRequest, ChatResponse, ContentPart, Message, Role, StopReason, ToolSpec, Usage,
};
use aai_runtime::*;
use aai_storage::Db;
use async_trait::async_trait;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

const SUMMARY: &str = "[older messages, condensed]";

/// Calls the named tool once per scripted entry, then answers.
#[derive(Default)]
struct Model {
    script: Mutex<VecDeque<&'static str>>,
    requests: Mutex<Vec<Vec<Message>>>,
}

#[async_trait]
impl ModelClient for Model {
    async fn select(
        &self,
        _needs: &ModelNeeds,
        _estimated: u32,
        _exclude: &[ModelRef],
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
        _ctx: &CallContext,
    ) -> Result<ChatResponse, ModelFailure> {
        self.requests.lock().unwrap().push(req.messages.clone());
        let next = self.script.lock().unwrap().pop_front();
        let (content, stop_reason) = match next {
            Some(id) => (
                ContentPart::ToolCall {
                    id: id.into(),
                    name: "write".into(),
                    arguments: json!({ "id": id }),
                },
                StopReason::ToolUse,
            ),
            None => (
                ContentPart::Text {
                    text: "Done.".into(),
                },
                StopReason::EndTurn,
            ),
        };
        Ok(ChatResponse {
            model: model.model_id.clone(),
            message: Message {
                role: Role::Assistant,
                content: vec![content],
            },
            stop_reason,
            usage: Usage {
                input_tokens: Some(1),
                output_tokens: Some(1),
                ..Default::default()
            },
        })
    }
}

type Asked = Result<(CompactionOffer, CompactionReach), RuntimeError>;

/// Asks for a compaction while the named call is running.
#[derive(Default)]
struct Tools {
    engine: OnceLock<Engine>,
    ask_during: Mutex<Option<&'static str>>,
    asked: Mutex<Option<Asked>>,
}

#[async_trait]
impl ToolExecutor for Tools {
    fn specs(&self, _run: &Run) -> Vec<ToolSpec> {
        vec![ToolSpec {
            name: "write".into(),
            description: String::new(),
            input_schema: json!({"type": "object"}),
        }]
    }
    fn effect(&self, _tool: &str) -> ToolEffect {
        ToolEffect::Write
    }
    async fn execute(&self, run: &Run, _tool: &str, args: &Value) -> ToolOutput {
        let due = *self.ask_during.lock().unwrap();
        if due.is_some_and(|id| args["id"] == id) {
            let engine = self.engine.get().unwrap();
            let asked = engine.compact_now(run.id).await;
            assert!(engine.run_context(run.id).await.unwrap().requested);
            *self.asked.lock().unwrap() = Some(asked);
        }
        ToolOutput::ok("written")
    }
}

/// Condenses everything before the mark into one line. Offers all but the
/// last two messages, once there are more than three.
struct Shaper;

impl RequestShaper for Shaper {
    fn transcript(&self, run: &Run, transcript: &[Message]) -> Vec<Message> {
        match run.state.compaction {
            Some(c) => {
                let mut view = vec![transcript[0].clone(), Message::user(SUMMARY)];
                view.extend_from_slice(&transcript[c.messages as usize..]);
                view
            }
            None => transcript.to_vec(),
        }
    }
    fn compaction_offer(&self, _run: &Run, transcript: &[Message]) -> Option<CompactionOffer> {
        (transcript.len() > 3).then(|| CompactionOffer {
            messages: transcript.len() as u32 - 2,
            frees_tokens: 1_000,
        })
    }
}

struct Env {
    engine: Engine,
    model: Arc<Model>,
    tools: Arc<Tools>,
    paused: Arc<AtomicBool>,
}

async fn env(script: &[&'static str]) -> Env {
    let db = Db::open_in_memory().await.unwrap();
    let model = Arc::new(Model::default());
    model.script.lock().unwrap().extend(script);
    let tools = Arc::new(Tools::default());
    let paused = Arc::new(AtomicBool::new(false));
    let flag = paused.clone();
    let engine = Engine::new(
        &db,
        EventBus::new(1024),
        model.clone(),
        tools.clone(),
        Arc::new(move |_: &Run| flag.load(Ordering::SeqCst).then(|| "paused".to_string())),
        EngineConfig::default(),
    )
    .with_shaper(Arc::new(Shaper));
    assert!(tools.engine.set(engine.clone()).is_ok());
    Env {
        engine,
        model,
        tools,
        paused,
    }
}

async fn start(e: &Env) -> RunId {
    let run = e
        .engine
        .start(StartRun {
            employee_id: EmployeeId::new(),
            company_id: None,
            task_id: None,
            objective: "Write things".into(),
            identity: AgentIdentity {
                name: "Ada".into(),
                ..Default::default()
            },
            needs: ModelNeeds {
                tools: true,
                ..Default::default()
            },
        })
        .await
        .unwrap();
    run.id
}

/// A run held by a pause, with `n` finished tool calls in its transcript.
async fn parked(e: &Env, n: usize) -> RunId {
    let id = start(e).await;
    let store = e.engine.store();
    for i in 0..n {
        let call = format!("old{i}");
        let m = Message {
            role: Role::Assistant,
            content: vec![ContentPart::ToolCall {
                id: call.clone(),
                name: "write".into(),
                arguments: json!({}),
            }],
        };
        store.append_message(id, &m).await.unwrap();
        store
            .append_message(id, &Message::tool_result(call, "written", false))
            .await
            .unwrap();
    }
    e.paused.store(true, Ordering::SeqCst);
    e.engine.run(id).await.unwrap();
    e.paused.store(false, Ordering::SeqCst);
    id
}

fn condensed(messages: &[Message]) -> bool {
    messages.iter().any(|m| m.text() == SUMMARY)
}

#[tokio::test]
async fn asked_during_a_tool_call_it_is_done_before_the_next_model_call() {
    let e = env(&["c1", "c2", "c3"]).await;
    *e.tools.ask_during.lock().unwrap() = Some("c2");
    let id = start(&e).await;
    let done = e.engine.run(id).await.unwrap().run;
    assert_eq!(done.status, AgentStatus::Completed);

    let asked = e.tools.asked.lock().unwrap().take().unwrap().unwrap();
    assert_eq!(asked.1, CompactionReach::NextStep);
    let requests = e.model.requests.lock().unwrap().clone();
    // One call per step: compacting made none of its own.
    assert_eq!(requests.len(), 4);
    assert!(requests[..2].iter().all(|r| !condensed(r)));
    assert!(requests[2..].iter().all(|r| condensed(r)), "{requests:?}");
    assert!(done.state.compaction.is_some());
    // The record keeps every message.
    let stored = e.engine.store().messages(id).await.unwrap();
    assert_eq!(stored.len(), 1 + 3 * 2 + 1);
    assert!(!condensed(&stored));
    assert!(!e.engine.run_context(id).await.unwrap().requested);
}

#[tokio::test]
async fn a_parked_run_is_compacted_at_once_and_continues_from_there() {
    let e = env(&[]).await;
    let id = parked(&e, 3).await;
    let before = e.engine.run_context(id).await.unwrap();
    assert!(before.offer.is_some());
    assert!(!condensed(&before.request.messages));

    let (offer, reach) = e.engine.compact_now(id).await.unwrap();
    assert_eq!(reach, CompactionReach::Now);
    let after = e.engine.run_context(id).await.unwrap();
    assert_eq!(after.run.status, before.run.status, "still parked");
    assert_eq!(after.run.state.compaction.unwrap().messages, offer.messages);
    assert!(condensed(&after.request.messages));
    assert!(e.model.requests.lock().unwrap().is_empty(), "no model call");

    let done = e.engine.run(id).await.unwrap().run;
    assert_eq!(done.status, AgentStatus::Completed);
    // What the meter showed is what the model was sent.
    assert_eq!(e.model.requests.lock().unwrap()[0], after.request.messages);
}

#[tokio::test]
async fn it_is_refused_when_there_is_nothing_to_gain_or_the_run_has_ended() {
    let e = env(&["c1", "c2"]).await;
    let id = start(&e).await;
    let err = e.engine.compact_now(id).await.unwrap_err();
    assert!(matches!(err, RuntimeError::CannotCompact(_)), "{err}");
    assert!(!e.engine.run_context(id).await.unwrap().requested);

    e.engine.run(id).await.unwrap();
    let err = e.engine.compact_now(id).await.unwrap_err();
    assert!(matches!(err, RuntimeError::CannotCompact(_)), "{err}");
    assert_eq!(e.engine.run_context(id).await.unwrap().offer, None);
}

#[tokio::test]
async fn a_rewind_forgets_the_compaction() {
    let e = env(&[]).await;
    let id = parked(&e, 3).await;
    e.engine.compact_now(id).await.unwrap();
    e.engine
        .rewind(
            id,
            RewindTo {
                to_step: 1,
                instruction: None,
                requested_by: "user test".into(),
            },
        )
        .await
        .unwrap();
    let c = e.engine.run_context(id).await.unwrap();
    assert_eq!(c.run.state.compaction, None);
    assert!(!condensed(&c.request.messages));
}
