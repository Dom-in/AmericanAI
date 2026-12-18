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

// ---- switching --------------------------------------------------------------

#[tokio::test]
async fn stays_on_one_model_while_it_is_healthy() {
    let (r, _db) = rig().await;
    r.fake.add(
        "Anthropic",
        "claude",
        None,
        true,
        vec![
            Step::Call("c1", "read_file", json!({"path": "a.rs"})),
            Step::Say("All done."),
        ],
    );
    r.fake.add("Google", "gemini", None, true, vec![]);
    let run = r.engine.start(start("Review a.rs")).await.unwrap();
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Completed);
    assert_eq!(rep.run.state.result.as_deref(), Some("All done."));
    assert!(rep.switches.is_empty());
    assert!(
        r.fake.requests_to("gemini").is_empty(),
        "must not switch without a reason"
    );
    assert_eq!(rep.run.state.model_switches, 0);
}

#[tokio::test]
async fn usage_limit_moves_work_to_another_provider_with_state_intact() {
    let (r, _db) = rig().await;
    let mut events = r.bus.subscribe();
    r.fake.add(
        "Anthropic",
        "claude",
        None,
        true,
        vec![
            Step::Call("c1", "write_file", json!({"path": "src/parser.rs"})),
            progress(
                "c2",
                "Wrote the tokenizer",
                "Use a hand-written lexer",
                "Write parser tests",
            ),
            Step::Fail(FailureKind::AccountUnavailable, "quota_exhausted"),
        ],
    );
    r.fake.add(
        "Google",
        "gemini",
        None,
        true,
        vec![Step::Say("Parser finished and tested.")],
    );

    let run = r.engine.start(start("Build the parser")).await.unwrap();
    let rep = r.engine.run(run.id).await.unwrap();

    assert_eq!(rep.run.status, AgentStatus::Completed);
    assert_eq!(rep.switches.len(), 1);
    assert_eq!(rep.switches[0].0.as_ref().unwrap().model_id, "claude");
    assert_eq!(rep.switches[0].1.model_id, "gemini");
    assert_eq!(rep.run.state.model_switches, 1);

    // The handover was persisted, with the reason and the recorded state.
    let h = &r.engine.store().handovers(run.id).await.unwrap()[0];
    assert!(matches!(h.reason, HandoverReason::UsageLimit { .. }));
    assert_eq!(h.from_model.as_ref().unwrap().model_id, "claude");
    assert_eq!(h.work_completed, vec!["Wrote the tokenizer"]);
    assert_eq!(h.decisions, vec!["Use a hand-written lexer"]);
    assert_eq!(h.files_modified, vec!["src/parser.rs"]);
    assert_eq!(
        h.next_recommended_action.as_deref(),
        Some("Write parser tests")
    );
    assert_eq!(
        h.last_completed_action.as_deref(),
        Some("Wrote the tokenizer")
    );

    // The replacement model received everything needed to continue.
    let to_gemini = &r.fake.requests_to("gemini")[0];
    let sys = to_gemini.system.as_ref().unwrap();
    for needle in [
        "Ada",
        "Rust Developer",
        "Build the parser",
        "Handover report",
        "usage limit reached",
        "Wrote the tokenizer",
        "Use a hand-written lexer",
        "src/parser.rs",
        "Write parser tests",
        "Anthropic / claude",
    ] {
        assert!(
            sys.contains(needle),
            "replacement context is missing {needle:?}"
        );
    }
    // ...including the full transcript: same conversation the first model had.
    let last_to_claude = r.fake.requests_to("claude").pop().unwrap();
    assert_eq!(
        to_gemini.messages, last_to_claude.messages,
        "conversation must be identical across the switch"
    );
    assert_eq!(to_gemini.model, "gemini");

    // Completed work was not repeated.
    assert_eq!(r.tools.count("write_file"), 1);

    // Event order: the handover is recorded before the switch.
    let ks = kinds(&mut events);
    let pos = |k: EventKind| {
        ks.iter()
            .position(|x| *x == k)
            .unwrap_or_else(|| panic!("missing {k:?} in {ks:?}"))
    };
    assert!(pos(EventKind::AgentStarted) < pos(EventKind::AgentHandover));
    assert!(pos(EventKind::AgentHandover) < pos(EventKind::AgentModelSwitched));
    assert!(pos(EventKind::AgentModelSwitched) < pos(EventKind::AgentCompleted));
}

#[tokio::test]
async fn rate_limit_switches_between_two_accounts_of_the_same_provider() {
    let (r, _db) = rig().await;
    // Same provider and model id, different accounts.
    let a = r.fake.add(
        "Anthropic",
        "claude",
        None,
        true,
        vec![Step::Fail(FailureKind::Transient, "rate_limited")],
    );
    let b = r.fake.add(
        "Anthropic",
        "claude",
        None,
        true,
        vec![Step::Say("Finished on the second account.")],
    );
    assert_ne!(a.account_id, b.account_id);
    let run = r.engine.start(start("Summarise the design")).await.unwrap();
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Completed);
    assert_eq!(
        rep.run.state.current_model.as_ref().unwrap().account_id,
        b.account_id
    );
    assert!(matches!(
        r.engine.store().handovers(run.id).await.unwrap()[0].reason,
        HandoverReason::ProviderUnavailable { .. }
    ));
}

#[tokio::test]
async fn provider_outage_falls_through_a_chain_of_providers() {
    let (r, _db) = rig().await;
    r.fake.add(
        "Anthropic",
        "claude",
        None,
        true,
        vec![Step::Fail(FailureKind::Transient, "server")],
    );
    r.fake.add(
        "Google",
        "gemini",
        None,
        true,
        vec![Step::Fail(FailureKind::AccountUnavailable, "auth")],
    );
    r.fake.add(
        "DeepSeek",
        "deepseek",
        None,
        true,
        vec![Step::Fail(FailureKind::Transient, "network")],
    );
    r.fake.add(
        "Ollama",
        "qwen-local",
        None,
        true,
        vec![Step::Say("Completed locally.")],
    );
    let run = r.engine.start(start("Classify the logs")).await.unwrap();
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Completed);
    let path: Vec<_> = rep
        .switches
        .iter()
        .map(|(_, to)| to.model_id.as_str())
        .collect();
    assert_eq!(path, ["gemini", "deepseek", "qwen-local"]);
    assert_eq!(r.engine.store().handovers(run.id).await.unwrap().len(), 3);
    // A failed model is never retried within the same activation.
    assert_eq!(r.fake.requests_to("claude").len(), 1);
}

#[tokio::test]
async fn bad_request_fails_the_run_without_switching() {
    let (r, _db) = rig().await;
    r.fake.add(
        "Anthropic",
        "claude",
        None,
        true,
        vec![Step::Fail(FailureKind::Fatal, "invalid_request")],
    );
    r.fake.add("Google", "gemini", None, true, vec![]);
    let run = r.engine.start(start("x")).await.unwrap();
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Failed);
    assert!(rep.switches.is_empty());
    assert!(r.fake.requests_to("gemini").is_empty());
    assert!(rep.run.finished_at.is_some());
}

#[tokio::test]
async fn replacement_without_tool_support_is_never_chosen() {
    let (r, _db) = rig().await;
    r.fake.add(
        "Anthropic",
        "claude",
        None,
        true,
        vec![Step::Fail(
            FailureKind::AccountUnavailable,
            "quota_exhausted",
        )],
    );
    r.fake.add("Local", "tiny-no-tools", None, false, vec![]);
    r.fake.add(
        "Mistral",
        "mistral",
        None,
        true,
        vec![Step::Say("Done with tools available.")],
    );
    let run = r.engine.start(start("Edit the config")).await.unwrap();
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Completed);
    assert_eq!(rep.run.state.current_model.unwrap().model_id, "mistral");
    assert!(r.fake.requests_to("tiny-no-tools").is_empty());
}

#[tokio::test]
async fn waits_when_no_compatible_model_exists_then_resumes_when_one_returns() {
    let (r, _db) = rig().await;
    r.fake.add(
        "Anthropic",
        "claude",
        None,
        true,
        vec![progress(
            "p",
            "Analysed the schema",
            "Keep UUIDs",
            "Write the migration",
        )],
    );
    r.fake.add("Local", "tiny-no-tools", None, false, vec![]);
    let run = r.engine.start(start("Migrate the database")).await.unwrap();

    r.fake.models.lock()[0].script.push_back(Step::Fail(
        FailureKind::AccountUnavailable,
        "quota_exhausted",
    ));
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::WaitingForResources);
    assert!(
        rep.run
            .state
            .status_reason
            .as_ref()
            .unwrap()
            .contains("no available model")
    );
    assert!(rep.run.state.current_model.is_none());
    assert_eq!(r.engine.waiting_for_resources().await.unwrap().len(), 1);

    // Still waiting if tried again while nothing has changed: no busy loop, no failure.
    r.fake.set_down(
        "claude",
        Some((FailureKind::AccountUnavailable, "quota_exhausted")),
    );
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::WaitingForResources);

    // The account recovers: the same run continues from its checkpoint.
    r.fake.set_down("claude", None);
    r.fake.models.lock()[0]
        .script
        .push_back(Step::Say("Migration written."));
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Completed);
    let resumed = r.fake.requests_to("claude").pop().unwrap();
    assert!(
        resumed.system.unwrap().contains("Analysed the schema"),
        "progress survived the wait"
    );
}

#[tokio::test]
async fn replacement_with_a_smaller_context_window_gets_a_fitted_context() {
    let (r, _db) = rig().await;
    // Build a long history on a large-context model, then lose it.
    let mut script: Vec<Step> = (0..30)
        .map(|i| {
            Step::Call(
                Box::leak(format!("r{i}").into_boxed_str()),
                "read_file",
                json!({"path": format!("file{i}.rs"), "pad": "x".repeat(600)}),
            )
        })
        .collect();
    script.push(progress(
        "p",
        "Read all thirty files",
        "Split the module in two",
        "Create lexer.rs",
    ));
    script.push(Step::Fail(
        FailureKind::AccountUnavailable,
        "quota_exhausted",
    ));
    r.fake
        .add("Anthropic", "claude-big", Some(200_000), true, script);
    r.fake.add(
        "Ollama",
        "small-local",
        Some(4_000),
        true,
        vec![Step::Say("Split complete.")],
    );

    let run = r
        .engine
        .start(start("Refactor the lexer module"))
        .await
        .unwrap();
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Completed);

    let big = r.fake.requests_to("claude-big").pop().unwrap();
    let small = &r.fake.requests_to("small-local")[0];
    assert!(
        big.estimate_tokens() > 4_000,
        "test setup: history must exceed the small window"
    );
    assert!(
        small.estimate_tokens() <= 4_000,
        "request must fit the replacement's window, got {}",
        small.estimate_tokens()
    );
    assert!(small.messages.len() < big.messages.len());
    assert_eq!(
        small.messages[0], big.messages[0],
        "the original instruction is kept"
    );
    let sys = small.system.as_ref().unwrap();
    assert!(
        sys.contains("Read all thirty files")
            && sys.contains("Split the module in two")
            && sys.contains("Create lexer.rs"),
        "structured state survives trimming"
    );
    // No tool result is separated from its call.
    for (i, m) in small.messages.iter().enumerate() {
        if m.role == Role::Tool {
            assert_eq!(small.messages[i - 1].role, Role::Assistant);
        }
    }
    // The stored transcript itself is never truncated.
    assert!(r.engine.store().message_count(run.id).await.unwrap() > 60);
}

#[tokio::test]
async fn many_agents_switch_at_the_same_time_without_mixing_state() {
    let (r, _db) = rig().await;
    r.fake.add("Anthropic", "claude", None, true, vec![]);
    r.fake.add("Google", "gemini", None, true, vec![]);
    r.fake.set_down(
        "claude",
        Some((FailureKind::AccountUnavailable, "quota_exhausted")),
    );

    let mut ids = vec![];
    for i in 0..12 {
        ids.push(
            r.engine
                .start(start(&format!("Objective number {i:02}")))
                .await
                .unwrap()
                .id,
        );
    }
    let handles: Vec<_> = ids
        .iter()
        .map(|id| {
            let e = r.engine.clone();
            let id = *id;
            tokio::spawn(async move { e.run(id).await })
        })
        .collect();
    for h in handles {
        let rep = h.await.unwrap().unwrap();
        assert_eq!(rep.run.status, AgentStatus::Completed);
        assert_eq!(rep.run.state.model_switches, 1);
    }
    for (i, id) in ids.iter().enumerate() {
        let hs = r.engine.store().handovers(*id).await.unwrap();
        assert_eq!(hs.len(), 1);
        assert_eq!(hs[0].run_id, *id);
        assert_eq!(hs[0].objective, format!("Objective number {i:02}"));
    }
    // Each request to the replacement carried exactly one run's objective.
    let reqs = r.fake.requests_to("gemini");
    assert_eq!(reqs.len(), 12);
    let mut seen = std::collections::HashSet::new();
    for req in reqs {
        let sys = req.system.unwrap();
        assert_eq!(
            sys.matches("Objective number").count(),
            1,
            "exactly one run's objective per request: {sys}"
        );
        let at = sys.find("Objective number").unwrap();
        seen.insert(sys[at..at + 19].to_string());
    }
    assert_eq!(
        seen.len(),
        12,
        "every run reached the replacement with its own objective"
    );
}

// ---- pause, blockers, limits ------------------------------------------------

#[tokio::test]
async fn pause_takes_effect_between_steps_and_resume_continues() {
    let (r, _db) = rig().await;
    r.fake.add(
        "Anthropic",
        "claude",
        None,
        true,
        vec![
            Step::Call("c1", "write_file", json!({"path": "a.rs"})),
            Step::Say("Finished after resume."),
        ],
    );
    let run = r.engine.start(start("Write a.rs")).await.unwrap();
    r.paused.store(true, Ordering::SeqCst);
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Paused);
    assert_eq!(
        rep.run.state.status_reason.as_deref(),
        Some("paused by owner")
    );
    assert!(r.fake.calls.lock().is_empty(), "nothing runs while paused");
    assert!(matches!(
        r.engine.store().handovers(run.id).await.unwrap()[0].reason,
        HandoverReason::Paused
    ));

    r.paused.store(false, Ordering::SeqCst);
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Completed);
    assert_eq!(r.tools.count("write_file"), 1);
}

#[tokio::test]
async fn agent_can_report_a_blocker_and_stops() {
    let (r, _db) = rig().await;
    let mut events = r.bus.subscribe();
    r.fake.add(
        "Anthropic",
        "claude",
        None,
        true,
        vec![Step::Call(
            "b",
            "report_blocker",
            json!({"reason": "No access to the staging database", "needs": "credentials"}),
        )],
    );
    let run = r.engine.start(start("Verify staging")).await.unwrap();
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Blocked);
    assert_eq!(
        rep.run.state.notes.blockers,
        vec!["No access to the staging database"]
    );
    let ks = kinds(&mut events);
    assert!(ks.contains(&EventKind::AgentBlocked) && ks.contains(&EventKind::AgentRequestedHelp));
    assert!(AgentStatus::Blocked.needs_attention());
}

#[tokio::test]
async fn runaway_loops_are_stopped_by_the_step_limit() {
    let db = Db::open_in_memory().await.unwrap();
    let r = rig_on(
        &db,
        Arc::new(Fake::default()),
        Arc::new(Tools::default()),
        EngineConfig {
            max_steps: 5,
            ..Default::default()
        },
    );
    let script = (0..50)
        .map(|i| {
            Step::Call(
                Box::leak(format!("c{i}").into_boxed_str()),
                "read_file",
                json!({"path": "a.rs"}),
            )
        })
        .collect();
    r.fake.add("Anthropic", "claude", None, true, script);
    let run = r.engine.start(start("Loop forever")).await.unwrap();
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Failed);
    assert!(rep.run.state.status_reason.unwrap().contains("step limit"));
    assert_eq!(r.fake.calls.lock().len(), 5);
}

#[tokio::test]
async fn a_run_cannot_be_executed_twice_at_once() {
    let (r, _db) = rig().await;
    r.fake.add(
        "Anthropic",
        "claude",
        None,
        true,
        vec![Step::Call("c1", "write_file", json!({"path": "a.rs"}))],
    );
    r.tools.hang_writes.store(true, Ordering::SeqCst);
    let run = r.engine.start(start("Write")).await.unwrap();
    let e = r.engine.clone();
    let first = tokio::spawn(async move { e.run(run.id).await });
    while r.tools.hung.load(Ordering::SeqCst) == 0 {
        tokio::task::yield_now().await;
    }
    assert!(matches!(
        r.engine.run(run.id).await,
        Err(RuntimeError::AlreadyRunning(_))
    ));
    first.abort();
}

// ---- crash recovery ---------------------------------------------------------

/// Simulate the process dying while a tool call is in flight, then restart
/// against the same database file.
#[tokio::test]
async fn restart_recovers_an_interrupted_agent_without_repeating_a_write() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("americanai.db");
    let run_id: RunId;
    {
        let db = Db::open(&path).await.unwrap();
        let r = rig_on(
            &db,
            Arc::new(Fake::default()),
            Arc::new(Tools::default()),
            EngineConfig::default(),
        );
        r.fake.add(
            "Anthropic",
            "claude",
            None,
            true,
            vec![
                progress(
                    "p",
                    "Designed the release plan",
                    "Ship as 1.0.0",
                    "Publish the release",
                ),
                Step::Call("pub1", "write_file", json!({"path": "CHANGELOG.md"})),
            ],
        );
        r.tools.hang_writes.store(true, Ordering::SeqCst);
        let run = r.engine.start(start("Prepare the release")).await.unwrap();
        run_id = run.id;
        let e = r.engine.clone();
        let task = tokio::spawn(async move { e.run(run_id).await });
        while r.tools.hung.load(Ordering::SeqCst) == 0 {
            tokio::task::yield_now().await;
        }
        task.abort(); // the "crash": no cleanup code runs
        let _ = task.await;
        assert_eq!(
            r.engine.store().get(run_id).await.unwrap().status,
            AgentStatus::Coding,
            "state on disk still says the agent was working"
        );
        db.close().await;
    }

    // ---- application restarts ----
    let db = Db::open(&path).await.unwrap();
    let r = rig_on(
        &db,
        Arc::new(Fake::default()),
        Arc::new(Tools::default()),
        EngineConfig::default(),
    );
    r.fake.add(
        "Google",
        "gemini",
        None,
        true,
        vec![
            Step::Call("chk", "read_file", json!({"path": "CHANGELOG.md"})),
            Step::Say("Verified the changelog and finished."),
        ],
    );
    let mut events = r.bus.subscribe();

    let recovered = r.engine.recover_interrupted().await.unwrap();
    assert_eq!(recovered.len(), 1);
    assert_eq!(recovered[0].id, run_id);
    assert_eq!(recovered[0].status, AgentStatus::Recovering);
    assert!(kinds(&mut events).contains(&EventKind::AgentRecovered));

    let exec = r
        .engine
        .store()
        .execution(run_id, "pub1")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(exec.status, ExecutionStatus::Uncertain);
    let h = r
        .engine
        .store()
        .handovers(run_id)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert!(matches!(h.reason, HandoverReason::Interrupted));
    assert_eq!(h.uncertain_operations.len(), 1);
    assert!(h.uncertain_operations[0].contains("write_file"));
    assert_eq!(h.work_completed, vec!["Designed the release plan"]);

    let rep = r.engine.run(run_id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Completed);
    assert_eq!(
        r.tools.count("write_file"),
        0,
        "an uncertain write must not be re-run automatically"
    );
    assert_eq!(
        r.tools.count("read_file"),
        1,
        "the new model verified the state instead"
    );

    // The original account is gone after the restart, so the run also moved to
    // a different provider. The new model was still told exactly what happened.
    assert_eq!(rep.switches.len(), 1);
    let first = &r.fake.requests_to("gemini")[0];
    let sys = first.system.as_ref().unwrap();
    assert!(
        sys.contains("Handover report")
            && sys.contains("UNKNOWN outcome")
            && sys.contains("Designed the release plan")
            && sys.contains("Publish the release"),
        "{sys}"
    );
    let last = first.messages.last().unwrap();
    assert!(
        matches!(&last.content[0], ContentPart::ToolResult { content, is_error: true, .. } if content.contains("OUTCOME UNKNOWN"))
    );
}

#[tokio::test]
async fn a_finished_action_is_not_repeated_when_its_result_was_not_yet_delivered() {
    let (r, _db) = rig().await;
    r.fake.add(
        "Anthropic",
        "claude",
        None,
        true,
        vec![Step::Calls(vec![
            ("pub", "publish", json!({"version": "1.0.0"})),
            ("rd", "read_file", json!({"path": "a.rs"})),
        ])],
    );
    let run = r.engine.start(start("Publish 1.0.0")).await.unwrap();

    // Drive one model turn by hand, then record that `publish` finished, as if
    // the process died right after the tool returned and before the result
    // reached the transcript.
    r.tools.hang_writes.store(false, Ordering::SeqCst);
    let store = r.engine.store().clone();
    let mut stored = store.get(run.id).await.unwrap();
    stored.status = AgentStatus::Working;
    stored.state.steps = 1;
    store.save(&mut stored).await.unwrap();
    store
        .append_message(
            run.id,
            &Message {
                role: Role::Assistant,
                content: vec![
                    ContentPart::ToolCall {
                        id: "pub".into(),
                        name: "publish".into(),
                        arguments: json!({"version": "1.0.0"}),
                    },
                    ContentPart::ToolCall {
                        id: "rd".into(),
                        name: "read_file".into(),
                        arguments: json!({"path": "a.rs"}),
                    },
                ],
            },
        )
        .await
        .unwrap();
    let rec = |id: &str, tool: &str, effect| ToolExecution {
        run_id: run.id,
        call_id: id.into(),
        tool: tool.into(),
        arguments: json!({}),
        effect,
        status: ExecutionStatus::Started,
        result: None,
        started_at: aai_core::now(),
        finished_at: None,
    };
    store
        .begin_execution(&rec("pub", "publish", ToolEffect::External))
        .await
        .unwrap();
    store
        .finish_execution(
            run.id,
            "pub",
            ExecutionStatus::Succeeded,
            Some(&ToolOutput::ok("published v1.0.0")),
        )
        .await
        .unwrap();
    store
        .begin_execution(&rec("rd", "read_file", ToolEffect::Read))
        .await
        .unwrap(); // started, never finished

    r.fake.models.lock()[0].script = vec![Step::Say("Release is out.")].into();
    r.engine.recover_interrupted().await.unwrap();
    let rep = r.engine.run(run.id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Completed);
    assert_eq!(
        r.tools.count("publish"),
        0,
        "publish already succeeded and must not run again"
    );
    assert_eq!(
        r.tools.count("read_file"),
        1,
        "a read-only call with an unknown outcome is safely repeated"
    );

    // The model saw the recorded result of the publish, not a second execution.
    let req = r.fake.requests_to("claude").pop().unwrap();
    let results: HashMap<String, String> = req
        .messages
        .iter()
        .flat_map(|m| &m.content)
        .filter_map(|p| match p {
            ContentPart::ToolResult {
                call_id, content, ..
            } => Some((call_id.clone(), content.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(results["pub"], "published v1.0.0");
    assert_eq!(results["rd"], "fn main() {}");
}

#[tokio::test]
async fn recovery_ignores_runs_that_were_not_mid_execution() {
    let (r, _db) = rig().await;
    r.fake
        .add("Anthropic", "claude", None, true, vec![Step::Say("done")]);
    let finished = r.engine.start(start("a")).await.unwrap();
    r.engine.run(finished.id).await.unwrap();
    let _never_started = r.engine.start(start("b")).await.unwrap();
    assert!(r.engine.recover_interrupted().await.unwrap().is_empty());
}
