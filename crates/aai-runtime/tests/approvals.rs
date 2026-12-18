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

#[tokio::test]
async fn a_held_call_stops_the_run_until_it_is_decided() {
    let r = rig(vec![Reply::Calls(vec![("d1", "deploy")])]).await;
    let run = held_run(&r).await;

    let awaited = run
        .state
        .awaiting_approval
        .clone()
        .expect("the run records what it waits for");
    assert_eq!(
        (
            awaited.approval_id.as_str(),
            awaited.call_id.as_str(),
            awaited.tool.as_str()
        ),
        ("appr-1", "d1", "deploy")
    );
    assert!(
        run.state
            .status_reason
            .as_deref()
            .unwrap()
            .contains("approve `deploy`")
    );
    assert!(
        AgentStatus::WaitingForApproval.needs_attention()
            && AgentStatus::WaitingForApproval.is_resumable()
    );
    // The model was not asked to carry on without the answer, and the call has no result yet.
    assert_eq!(r.model.requests.lock().len(), 1);
    assert!(
        !r.engine
            .store()
            .messages(run.id)
            .await
            .unwrap()
            .iter()
            .flat_map(|m| &m.content)
            .any(|p| matches!(p, ContentPart::ToolResult { .. }))
    );
    let exec = r
        .engine
        .store()
        .execution(run.id, "d1")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(exec.status, ExecutionStatus::AwaitingApproval);
    assert_eq!(
        exec.result.unwrap().held_for_approval.as_deref(),
        Some("appr-1")
    );

    // Asking it to continue changes nothing while undecided.
    assert!(!r.engine.approval_decided(&run).await.unwrap());
    let again = r.engine.run(run.id).await.unwrap();
    assert_eq!(again.run.status, AgentStatus::WaitingForApproval);
    assert_eq!(r.model.requests.lock().len(), 1);
    assert_eq!(
        r.tools.count("deploy"),
        1,
        "the held call is never executed again by the engine"
    );
    assert_eq!(r.engine.waiting_for_approval().await.unwrap().len(), 1);

    // It survives a restart: it was not mid-execution, so it is not "recovered".
    assert!(r.engine.recover_interrupted().await.unwrap().is_empty());
}

#[tokio::test]
async fn an_approved_call_feeds_its_real_result_back_at_exactly_that_point() {
    let r = rig(vec![
        Reply::Calls(vec![("d1", "deploy")]),
        Reply::Say("Released."),
    ])
    .await;
    let run = held_run(&r).await;

    let output = ToolOutput::ok("deployed v2.0 to production");
    r.engine
        .resolve_approval(run.id, "appr-1", ApprovalResolution::Approved { output })
        .await
        .unwrap();
    assert!(
        r.engine
            .approval_decided(&r.engine.store().get(run.id).await.unwrap())
            .await
            .unwrap()
    );
    let rep = r.engine.run(run.id).await.unwrap();

    assert_eq!(rep.run.status, AgentStatus::Completed);
    assert_eq!(rep.run.state.result.as_deref(), Some("Released."));
    assert!(rep.run.state.awaiting_approval.is_none());
    let reqs = r.model.requests.lock().clone();
    assert_eq!(reqs.len(), 2);
    let shown = results(&reqs[1]);
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].0, "d1");
    assert!(
        shown[0].1.contains("deployed v2.0 to production"),
        "{shown:?}"
    );
    assert_eq!(r.tools.count("deploy"), 1, "no duplicate execution");
    assert_eq!(
        r.engine
            .store()
            .execution(run.id, "d1")
            .await
            .unwrap()
            .unwrap()
            .status,
        ExecutionStatus::Succeeded
    );

    // A decision is applied once.
    let twice = r
        .engine
        .resolve_approval(
            run.id,
            "appr-1",
            ApprovalResolution::Rejected { reason: None },
        )
        .await;
    assert!(
        matches!(twice, Err(RuntimeError::NotAwaitingApproval { .. })),
        "{twice:?}"
    );
}

#[tokio::test]
async fn a_rejected_call_is_reported_to_the_model_with_the_reason() {
    let r = rig(vec![
        Reply::Calls(vec![("d1", "deploy")]),
        Reply::Say("Stopped without deploying."),
    ])
    .await;
    let run = held_run(&r).await;

    r.engine
        .resolve_approval(
            run.id,
            "appr-1",
            ApprovalResolution::Rejected {
                reason: Some("freeze until Monday".into()),
            },
        )
        .await
        .unwrap();
    let rep = r.engine.run(run.id).await.unwrap();

    assert_eq!(rep.run.status, AgentStatus::Completed);
    let shown = results(&r.model.requests.lock()[1]);
    assert!(
        shown[0].1.contains("REJECTED") && shown[0].1.contains("freeze until Monday"),
        "{shown:?}"
    );
    assert_eq!(r.tools.count("deploy"), 1);
    assert_eq!(
        r.engine
            .store()
            .execution(run.id, "d1")
            .await
            .unwrap()
            .unwrap()
            .status,
        ExecutionStatus::Failed
    );
}

#[tokio::test]
async fn unknown_approvals_and_wrong_runs_are_refused() {
    let r = rig(vec![Reply::Calls(vec![("d1", "deploy")])]).await;
    let run = held_run(&r).await;
    let other = r.engine.start(start()).await.unwrap();
    for (id, approval) in [(run.id, "appr-9"), (other.id, "appr-1")] {
        let e = r
            .engine
            .resolve_approval(id, approval, ApprovalResolution::Rejected { reason: None })
            .await;
        assert!(
            matches!(e, Err(RuntimeError::NotAwaitingApproval { .. })),
            "{e:?}"
        );
    }
    let core: aai_core::CoreError = RuntimeError::NotAwaitingApproval {
        run: run.id,
        approval: "x".into(),
    }
    .into();
    assert_eq!(core.code(), "conflict");
}

#[tokio::test]
async fn a_decision_the_engine_was_not_told_about_is_found_through_the_tool_layer() {
    let r = rig(vec![
        Reply::Calls(vec![("d1", "deploy")]),
        Reply::Say("Done after approval."),
    ])
    .await;
    let run = held_run(&r).await;

    // Decided in the approval store, but `resolve_approval` never called
    // (for example the application stopped in between).
    *r.tools.known.lock() = Some(ApprovalResolution::Approved {
        output: ToolOutput::ok("approved and run (outcome: success)"),
    });
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Completed);
    assert!(
        results(&r.model.requests.lock()[1])[0]
            .1
            .contains("outcome: success")
    );
    assert_eq!(r.tools.count("deploy"), 1);
    assert_eq!(
        r.engine
            .store()
            .execution(run.id, "d1")
            .await
            .unwrap()
            .unwrap()
            .status,
        ExecutionStatus::Succeeded
    );
}

#[tokio::test]
async fn calls_after_a_held_one_wait_with_it_and_run_once_it_is_decided() {
    let r = rig(vec![
        Reply::Calls(vec![
            ("r1", "read_file"),
            ("d1", "deploy"),
            ("r2", "read_file"),
        ]),
        Reply::Say("All done."),
    ])
    .await;
    let run = held_run(&r).await;
    assert_eq!(
        *r.tools.executed.lock(),
        ["read_file", "deploy"],
        "the call after the held one has not run"
    );

    r.engine
        .resolve_approval(
            run.id,
            "appr-1",
            ApprovalResolution::Approved {
                output: ToolOutput::ok("deployed"),
            },
        )
        .await
        .unwrap();
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Completed);
    assert_eq!(
        *r.tools.executed.lock(),
        ["read_file", "deploy", "read_file"]
    );
    let shown: Vec<String> = results(&r.model.requests.lock()[1])
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    assert_eq!(shown, ["r1", "d1", "r2"], "results in call order");
}

// ---- provider retry-after ----------------------------------------------------

#[tokio::test]
async fn a_provider_retry_after_is_kept_on_a_run_waiting_for_a_model() {
    let limited = ModelFailure::new(
        FailureKind::Transient,
        "rate_limited",
        "rate limited (retry after 90s)",
    )
    .with_retry_after(Some(Duration::from_secs(90)));
    let r = rig(vec![Reply::Fail(limited)]).await;
    let run = r.engine.start(start()).await.unwrap();
    let before = aai_core::now();
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::WaitingForResources);
    let at = rep
        .run
        .state
        .retry_at
        .expect("the provider's retry-after is kept");
    let wait = (at - before).num_seconds();
    assert!((89..=91).contains(&wait), "{wait}");

    // Without one, nothing is invented.
    let r = rig(vec![Reply::Fail(ModelFailure::new(
        FailureKind::Transient,
        "server_error",
        "500",
    ))])
    .await;
    let run = r.engine.start(start()).await.unwrap();
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::WaitingForResources);
    assert_eq!(rep.run.state.retry_at, None);
}

// ---- status filter -----------------------------------------------------------

#[tokio::test]
async fn listing_by_status_reads_only_matching_runs() {
    let r = rig(vec![]).await;
    let a = r.engine.start(start()).await.unwrap();
    let b = r.engine.start(start()).await.unwrap();
    let done = r.engine.run(b.id).await.unwrap().run;
    assert_eq!(done.status, AgentStatus::Completed);

    // A damaged run in a status nobody asked for must not break the listing:
    // only matching rows are read, in SQL.
    sqlx::query("UPDATE agent_runs SET state='not json' WHERE id=?")
        .bind(b.id.to_string())
        .execute(r.db.pool())
        .await
        .unwrap();

    let available = r
        .engine
        .store()
        .list_by_statuses(&[AgentStatus::Available, AgentStatus::Paused])
        .await
        .unwrap();
    assert_eq!(available.iter().map(|r| r.id).collect::<Vec<_>>(), [a.id]);
    assert!(
        r.engine
            .store()
            .list_by_statuses(&[])
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        r.engine
            .store()
            .list_by_statuses(&[AgentStatus::Completed])
            .await
            .is_err(),
        "the damaged run is still reported when asked for"
    );
}
