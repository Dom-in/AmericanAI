//! Rewinding a run to step N cuts the transcript there, keeps the cut-off
//! part as an archived branch, and lets the run continue from that step.

use aai_core::EventBus;
use aai_core::id::{AccountId, EmployeeId};
use aai_gateway::{
    CallContext, ChatRequest, ChatResponse, ContentPart, Message, Role, StopReason, ToolSpec, Usage,
};
use aai_runtime::*;
use aai_storage::Db;
use async_trait::async_trait;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

/// Each scripted turn is a list of call ids (tool `write`); an empty
/// script ends the run with a text answer.
#[derive(Default)]
struct Model {
    script: Mutex<VecDeque<Vec<&'static str>>>,
    /// The last message of every request, to see what the model was told.
    last_seen: Mutex<Vec<Message>>,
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
        if let Some(m) = req.messages.last() {
            self.last_seen.lock().unwrap().push(m.clone());
        }
        let next = self.script.lock().unwrap().pop_front();
        let (content, stop) = match next {
            Some(calls) => (
                calls
                    .into_iter()
                    .map(|id| ContentPart::ToolCall {
                        id: id.into(),
                        name: "write".into(),
                        arguments: json!({ "id": id }),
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

#[derive(Default)]
struct Tools {
    executed: Mutex<Vec<String>>,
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
    async fn execute(&self, _run: &Run, _tool: &str, args: &Value) -> ToolOutput {
        let id = args["id"].as_str().unwrap_or_default().to_string();
        self.executed.lock().unwrap().push(id.clone());
        ToolOutput::ok(format!("wrote {id}"))
    }
}

async fn setup(script: Vec<Vec<&'static str>>) -> (Engine, Arc<Model>, Arc<Tools>, Run) {
    let db = Db::open_in_memory().await.unwrap();
    let model = Arc::new(Model::default());
    model.script.lock().unwrap().extend(script);
    let tools = Arc::new(Tools::default());
    let engine = Engine::new(
        &db,
        EventBus::new(1024),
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
            objective: "Write three things".into(),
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
    (engine, model, tools, run)
}

fn to(step: u32, instruction: Option<&str>) -> RewindTo {
    RewindTo {
        to_step: step,
        instruction: instruction.map(str::to_string),
        requested_by: "user test".into(),
    }
}

fn assistant_turns(t: &[Message]) -> usize {
    t.iter().filter(|m| m.role == Role::Assistant).count()
}

#[tokio::test]
async fn a_rewind_cuts_the_transcript_and_archives_the_rest() {
    let (engine, _, _, run) = setup(vec![vec!["c1"], vec!["c2"], vec!["c3"]]).await;
    let done = engine.run(run.id).await.unwrap().run;
    assert_eq!(done.status, AgentStatus::Completed);
    assert_eq!(done.state.steps, 4);
    let full = engine.store().messages(run.id).await.unwrap();

    let plan = engine.rewind_plan(run.id, 2).await.unwrap();
    assert_eq!((plan.to_step, plan.from_step), (2, 4));
    let cut: Vec<&str> = plan.executions.iter().map(|e| e.call_id.as_str()).collect();
    assert_eq!(cut, ["c3"]);
    // A plan changes nothing.
    assert_eq!(engine.store().messages(run.id).await.unwrap(), full);

    let rewind = engine
        .rewind(run.id, to(2, Some("Use the other folder")))
        .await
        .unwrap();
    assert_eq!((rewind.to_step, rewind.from_step), (2, 4));
    assert_eq!(rewind.instruction.as_deref(), Some("Use the other folder"));

    let after = engine.store().get(run.id).await.unwrap();
    assert_eq!(after.status, AgentStatus::Paused);
    assert_eq!(after.state.steps, 2);
    assert_eq!(after.state.result, None);
    assert_eq!(after.finished_at, None);

    let transcript = engine.store().messages(run.id).await.unwrap();
    assert_eq!(assistant_turns(&transcript), 2);
    let notice = transcript.last().unwrap();
    assert_eq!(notice.role, Role::User);
    let text = notice.text();
    assert!(text.contains("step 2"), "{text}");
    assert!(
        text.contains("NOT"),
        "outside effects are not undone: {text}"
    );
    assert!(text.contains("Use the other folder"), "{text}");

    // Nothing lost: kept transcript + archived branch = the full transcript.
    let kept = transcript.len() - 1;
    assert_eq!(&transcript[..kept], &full[..kept]);
    let archived: Vec<Message> = rewind
        .archived
        .messages
        .iter()
        .map(|m| m.message.clone())
        .collect();
    assert_eq!(archived, full[kept..].to_vec());
    assert_eq!(rewind.archived.status, AgentStatus::Completed);
    assert_eq!(rewind.archived.state.steps, 4);
    assert_eq!(rewind.archived.executions.len(), 1);
    // The cut-off call's record moved to the archive.
    assert!(
        engine
            .store()
            .execution(run.id, "c3")
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        engine
            .store()
            .execution(run.id, "c2")
            .await
            .unwrap()
            .is_some()
    );

    let listed = engine.store().rewinds(run.id).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, rewind.id);
    assert_eq!(listed[0].archived.messages.len(), archived.len());
}

#[tokio::test]
async fn the_run_continues_from_the_step_it_was_rewound_to() {
    let (engine, model, tools, run) = setup(vec![vec!["c1"], vec!["c2"]]).await;
    engine.run(run.id).await.unwrap();
    engine.rewind(run.id, to(1, Some("Again"))).await.unwrap();

    // The continued run reuses a call id of the cut-off branch: it runs again.
    model.script.lock().unwrap().push_back(vec!["c2"]);
    let done = engine.run(run.id).await.unwrap().run;
    assert_eq!(done.status, AgentStatus::Completed);
    assert_eq!(done.state.steps, 3, "1 kept + 2 new");
    assert_eq!(*tools.executed.lock().unwrap(), ["c1", "c2", "c2"]);
    // The model's first turn after the rewind saw the notice.
    let seen = model.last_seen.lock().unwrap();
    let notice = seen
        .iter()
        .find(|m| m.role == Role::User && m.text().contains("rewound"))
        .expect("the model was told about the rewind");
    assert!(notice.text().contains("Again"));
}

#[tokio::test]
async fn there_is_nothing_to_rewind_at_or_after_the_last_step() {
    let (engine, _, _, run) = setup(vec![vec!["c1"]]).await;
    engine.run(run.id).await.unwrap();
    for step in [2, 3] {
        let err = engine.rewind(run.id, to(step, None)).await.unwrap_err();
        assert!(matches!(err, RuntimeError::CannotRewind(_)), "{err}");
    }
    assert_eq!(engine.store().rewinds(run.id).await.unwrap().len(), 0);
    // Step 0: back to the start.
    engine.rewind(run.id, to(0, None)).await.unwrap();
    let t = engine.store().messages(run.id).await.unwrap();
    assert_eq!(assistant_turns(&t), 0);
    assert_eq!(t.len(), 2, "the opening message and the notice");
}

#[tokio::test]
async fn a_run_holding_a_call_for_a_decision_cannot_be_rewound() {
    let (engine, _, _, run) = setup(vec![vec!["c1"]]).await;
    engine.run(run.id).await.unwrap();
    let mut r = engine.store().get(run.id).await.unwrap();
    r.status = AgentStatus::WaitingForApproval;
    engine.store().save(&mut r).await.unwrap();
    let err = engine.rewind(run.id, to(0, None)).await.unwrap_err();
    assert!(matches!(err, RuntimeError::CannotRewind(_)), "{err}");
    let err = engine.rewind_plan(run.id, 0).await.unwrap_err();
    assert!(matches!(err, RuntimeError::CannotRewind(_)), "{err}");
}
