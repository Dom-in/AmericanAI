//! End-to-end failover: agent runtime -> router -> gateway -> providers.
//!
//! Only the providers are scripted. Account health, cooldowns, model
//! selection, usage recording, handovers and checkpoints are the real code.

use aai_core::EventBus;
use aai_core::id::{AccountId, EmployeeId};
use aai_gateway::*;
use aai_router::Router;
use aai_runtime::{
    AgentIdentity, AgentStatus, Engine, EngineConfig, HandoverReason, ModelNeeds, NoTools, Run,
    StartRun,
};
use aai_storage::Db;
use aai_workforce::{AgentModelPolicy, FallbackEntry, RetryConfig, RoutedModels};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

struct World {
    db: Db,
    gw: Gateway,
    engine: Engine,
}

async fn world() -> World {
    let db = Db::open_in_memory().await.unwrap();
    let bus = EventBus::new(4096);
    let gw = Gateway::new(&db, Arc::new(MemorySecretStore::default()), bus.clone());
    let router = Router::new(&db, gw.clone(), bus.clone());
    let models = RoutedModels::new(&db, router).with_retry(RetryConfig {
        max_retries: 2,
        base_delay: Duration::ZERO,
        max_delay: Duration::ZERO,
        max_retry_after: Duration::from_secs(1),
    });
    let never_pause = |_: &Run| None::<String>;
    let engine = Engine::new(
        &db,
        bus,
        Arc::new(models),
        Arc::new(NoTools),
        Arc::new(never_pause),
        EngineConfig::default(),
    );
    World { db, gw, engine }
}

impl World {
    /// Connect an account backed by a scripted provider. Lower priority is preferred.
    async fn account(
        &self,
        name: &str,
        priority: i64,
        mock: MockProvider,
    ) -> (AccountId, MockProvider) {
        let acc = self
            .gw
            .add_account(NewAccount {
                provider: ProviderKind::Mock,
                display_name: name.into(),
                base_url: None,
                api_key: None,
                account_group: None,
                priority: Some(priority),
                monthly_limit_usd: None,
            })
            .await
            .unwrap();
        self.gw.install_provider(acc.id, Arc::new(mock.clone()));
        self.gw.discover_models(acc.id).await.unwrap();
        (acc.id, mock)
    }

    async fn start(&self, objective: &str, policy: serde_json::Value) -> aai_core::id::RunId {
        self.engine
            .start(StartRun {
                employee_id: EmployeeId::new(),
                company_id: None,
                task_id: None,
                objective: objective.into(),
                identity: AgentIdentity {
                    name: "Ada".into(),
                    title: "Rust Developer".into(),
                    instructions: String::new(),
                },
                needs: ModelNeeds {
                    tools: true,
                    vision: false,
                    task_kind: Some("rust_development".into()),
                    policy,
                },
            })
            .await
            .unwrap()
            .id
    }
}

fn rate_limited() -> MockStep {
    MockStep::Fail(ProviderError::RateLimited { retry_after: None })
}

fn quota() -> MockStep {
    MockStep::Fail(ProviderError::QuotaExhausted(
        "monthly usage limit reached".into(),
    ))
}

fn say(t: &str) -> MockStep {
    MockStep::Text(t.into())
}

fn progress(model: &str, completed: &str, next: &str) -> MockStep {
    MockStep::Respond(ChatResponse {
        model: model.into(),
        message: Message {
            role: Role::Assistant,
            content: vec![ContentPart::ToolCall {
                id: "p1".into(),
                name: "record_progress".into(),
                arguments: json!({"completed": [completed], "next_action": next}),
            }],
        },
        stop_reason: StopReason::ToolUse,
        usage: Usage {
            input_tokens: Some(50),
            output_tokens: Some(20),
            ..Default::default()
        },
    })
}

#[tokio::test]
async fn a_brief_rate_limit_is_retried_on_the_same_model_without_switching() {
    let w = world().await;
    let (_, a) = w
        .account("Claude A", 1, MockProvider::new(&["claude"]))
        .await;
    let (_, b) = w.account("Gemini", 2, MockProvider::new(&["gemini"])).await;
    a.push(rate_limited())
        .push(say("Finished after a short wait."));

    let id = w.start("Write the changelog", json!(null)).await;
    let rep = w.engine.run(id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Completed);
    assert!(
        rep.switches.is_empty(),
        "a temporary retry resolved it: no switch"
    );
    assert_eq!(a.requests().len(), 2);
    assert!(b.requests().is_empty());
    assert!(w.engine.store().handovers(id).await.unwrap().is_empty());
}

#[tokio::test]
async fn persistent_rate_limit_switches_to_a_second_account_of_the_same_provider() {
    let w = world().await;
    let (a_id, a) = w
        .account("Claude personal", 1, MockProvider::new(&["claude"]))
        .await;
    let (b_id, b) = w
        .account("Claude work", 2, MockProvider::new(&["claude"]))
        .await;
    a.push(rate_limited())
        .push(rate_limited())
        .push(rate_limited());
    b.push(say("Done on the second account."));

    let id = w.start("Summarise the design doc", json!(null)).await;
    let rep = w.engine.run(id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Completed);
    assert_eq!(rep.switches.len(), 1);
    assert_eq!(
        rep.run.state.current_model.as_ref().unwrap().account_id,
        b_id
    );
    assert_eq!(
        a.requests().len(),
        3,
        "initial attempt plus two retries, then stop"
    );
    assert_eq!(
        b.requests()[0].messages,
        a.requests()[2].messages,
        "the same conversation continues on the new account"
    );

    // Real gateway state: the first account is cooling down, the second is healthy.
    let now = aai_core::now();
    assert!(!w.gw.account(a_id).await.unwrap().is_usable_at(now));
    assert_eq!(
        w.gw.account(b_id).await.unwrap().health.status,
        HealthStatus::Healthy
    );
    // Every attempt was recorded as real usage.
    let usage =
        w.gw.usage()
            .summary(now - chrono::Duration::hours(1), None)
            .await
            .unwrap();
    assert_eq!((usage.requests, usage.failures), (4, 3));
}

#[tokio::test]
async fn usage_limit_moves_work_across_providers_and_the_limited_account_is_left_alone() {
    let w = world().await;
    let (a_id, a) = w.account("Claude", 1, MockProvider::new(&["claude"])).await;
    let (_, b) = w.account("Gemini", 2, MockProvider::new(&["gemini"])).await;
    a.push(progress(
        "claude",
        "Implemented the tokenizer",
        "Write the parser tests",
    ))
    .push(quota());
    b.push(say("Parser tests written."));

    let id = w.start("Build the parser", json!(null)).await;
    let rep = w.engine.run(id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Completed);
    assert_eq!(rep.switches.len(), 1);
    assert_eq!(a.requests().len(), 2, "a hard usage limit is not retried");

    let h = &w.engine.store().handovers(id).await.unwrap()[0];
    assert!(
        matches!(&h.reason, HandoverReason::UsageLimit { detail } if detail.contains("monthly usage limit"))
    );
    assert_eq!(h.work_completed, vec!["Implemented the tokenizer"]);

    let to_gemini = &b.requests()[0];
    assert_eq!(to_gemini.model, "gemini");
    let sys = to_gemini.system.as_ref().unwrap();
    assert!(
        sys.contains("Handover report")
            && sys.contains("Implemented the tokenizer")
            && sys.contains("Write the parser tests"),
        "{sys}"
    );
    assert_eq!(to_gemini.messages, a.requests()[1].messages);

    let acc = w.gw.account(a_id).await.unwrap();
    assert_eq!(acc.health.status, HealthStatus::Unavailable);

    // A new task goes straight to the healthy provider: the limited account is not hammered.
    b.push(say("Second task done."));
    let id2 = w.start("Document the parser", json!(null)).await;
    let rep2 = w.engine.run(id2).await.unwrap();
    assert_eq!(rep2.run.status, AgentStatus::Completed);
    assert!(rep2.switches.is_empty());
    assert_eq!(
        a.requests().len(),
        2,
        "no further requests to the account that reported a usage limit"
    );
}

#[tokio::test]
async fn provider_outage_falls_through_the_chain() {
    let w = world().await;
    let (_, a) = w.account("Claude", 1, MockProvider::new(&["claude"])).await;
    let (_, b) = w.account("Gemini", 2, MockProvider::new(&["gemini"])).await;
    let (_, c) = w
        .account("Ollama", 3, MockProvider::new(&["qwen-local"]))
        .await;
    for _ in 0..3 {
        a.push(MockStep::Fail(ProviderError::Server {
            status: 503,
            message: "overloaded".into(),
        }));
        b.push(MockStep::Fail(ProviderError::Network(
            "connection reset".into(),
        )));
    }
    c.push(say("Completed on the local model."));

    let id = w.start("Classify the build logs", json!(null)).await;
    let rep = w.engine.run(id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Completed);
    let path: Vec<_> = rep
        .switches
        .iter()
        .map(|(_, to)| to.model_id.as_str())
        .collect();
    assert_eq!(path, ["gemini", "qwen-local"]);
    let reasons = w.engine.store().handovers(id).await.unwrap();
    assert!(
        reasons
            .iter()
            .all(|h| matches!(h.reason, HandoverReason::ProviderUnavailable { .. }))
    );
}

#[tokio::test]
async fn the_owners_fallback_order_is_honoured_over_account_priority() {
    let w = world().await;
    let (a_id, a) = w.account("Claude", 1, MockProvider::new(&["claude"])).await;
    let (b_id, b) = w.account("Gemini", 2, MockProvider::new(&["gemini"])).await;
    let (c_id, c) = w
        .account("DeepSeek", 3, MockProvider::new(&["deepseek"]))
        .await;
    c.push(quota());
    b.push(say("Done on the second choice."));

    // Priority says Claude first; the owner says DeepSeek, then Gemini, then Claude.
    let policy = AgentModelPolicy {
        fallback_order: vec![
            FallbackEntry {
                account_id: c_id,
                model_id: None,
            },
            FallbackEntry {
                account_id: b_id,
                model_id: Some("gemini".into()),
            },
            FallbackEntry {
                account_id: a_id,
                model_id: None,
            },
        ],
        ..Default::default()
    };
    let id = w
        .start("Refactor the lexer", serde_json::to_value(policy).unwrap())
        .await;
    let rep = w.engine.run(id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Completed);
    assert_eq!(c.requests().len(), 1);
    assert_eq!(b.requests().len(), 1);
    assert!(a.requests().is_empty(), "the third choice was never needed");
}

#[tokio::test]
async fn only_listed_restricts_an_agent_to_its_permitted_models() {
    let w = world().await;
    let (_, a) = w.account("Claude", 1, MockProvider::new(&["claude"])).await;
    let (b_id, b) = w
        .account("Ollama", 2, MockProvider::new(&["qwen-local"]))
        .await;
    b.push(quota());
    let policy = AgentModelPolicy {
        fallback_order: vec![FallbackEntry {
            account_id: b_id,
            model_id: None,
        }],
        only_listed: true,
        ..Default::default()
    };
    let id = w
        .start("Private analysis", serde_json::to_value(policy).unwrap())
        .await;
    let rep = w.engine.run(id).await.unwrap();
    assert_eq!(
        rep.run.status,
        AgentStatus::WaitingForResources,
        "must wait rather than use a model the agent is not allowed to use"
    );
    assert!(a.requests().is_empty());
}

#[tokio::test]
async fn a_replacement_that_cannot_call_tools_is_skipped() {
    let w = world().await;
    let (_, a) = w.account("Claude", 1, MockProvider::new(&["claude"])).await;
    let mut no_tools = ModelInfo::basic("tiny-chat");
    no_tools.context_window = Some(8_000);
    no_tools.capabilities = Capabilities {
        tools: Support::No,
        streaming: Support::Yes,
        ..Default::default()
    };
    let (_, b) = w
        .account("Tiny local", 2, MockProvider::with_models(vec![no_tools]))
        .await;
    let (_, c) = w
        .account("Mistral", 3, MockProvider::new(&["mistral"]))
        .await;
    a.push(quota());
    c.push(say("Done with a tool-capable model."));

    let id = w.start("Edit the config file", json!(null)).await;
    let rep = w.engine.run(id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Completed);
    assert_eq!(rep.run.state.current_model.unwrap().model_id, "mistral");
    assert!(
        b.requests().is_empty(),
        "a model without tool calling cannot continue tool-based work"
    );
}

#[tokio::test]
async fn work_waits_when_every_account_is_limited_and_resumes_when_one_recovers() {
    let w = world().await;
    let (a_id, a) = w.account("Claude", 1, MockProvider::new(&["claude"])).await;
    let (_, b) = w.account("Gemini", 2, MockProvider::new(&["gemini"])).await;
    a.push(progress(
        "claude",
        "Mapped the module graph",
        "Split the storage module",
    ))
    .push(quota());
    b.push(quota());

    let id = w.start("Restructure the crate", json!(null)).await;
    let rep = w.engine.run(id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::WaitingForResources);
    assert_eq!(w.engine.waiting_for_resources().await.unwrap().len(), 1);

    // Nothing changed: it keeps waiting, and no provider is contacted.
    let before = (a.requests().len(), b.requests().len());
    assert_eq!(
        w.engine.run(id).await.unwrap().run.status,
        AgentStatus::WaitingForResources
    );
    assert_eq!(
        (a.requests().len(), b.requests().len()),
        before,
        "accounts in cooldown are not retried"
    );

    // The owner tops up the first account.
    w.gw.reset_health(a_id).await.unwrap();
    a.push(say("Storage module split."));
    let rep = w.engine.run(id).await.unwrap();
    assert_eq!(rep.run.status, AgentStatus::Completed);
    let resumed = a.requests().pop().unwrap();
    let sys = resumed.system.unwrap();
    assert!(
        sys.contains("Mapped the module graph") && sys.contains("Split the storage module"),
        "progress survived the wait: {sys}"
    );
}

#[tokio::test]
async fn many_agents_fail_over_at_once() {
    let w = world().await;
    let (_, a) = w.account("Claude", 1, MockProvider::new(&["claude"])).await;
    let (_, b) = w.account("Gemini", 2, MockProvider::new(&["gemini"])).await;
    for _ in 0..40 {
        a.push(quota());
    }
    let mut ids = vec![];
    for i in 0..10 {
        ids.push(w.start(&format!("Task {i}"), json!(null)).await);
    }
    let handles: Vec<_> = ids
        .iter()
        .map(|id| {
            let e = w.engine.clone();
            let id = *id;
            tokio::spawn(async move { e.run(id).await })
        })
        .collect();
    for h in handles {
        let rep = h.await.unwrap().unwrap();
        assert_eq!(rep.run.status, AgentStatus::Completed);
        assert_eq!(rep.run.state.current_model.unwrap().model_id, "gemini");
    }
    assert_eq!(
        b.requests().len(),
        10,
        "each agent finished exactly once on the fallback"
    );
    assert!(
        a.requests().len() <= 10,
        "no agent retried the limited account"
    );
}

#[tokio::test]
async fn the_owners_default_fallback_order_applies_when_an_employee_has_none() {
    let w = world().await;
    let (a, ma) = w.account("Claude", 1, MockProvider::new(&["claude"])).await;
    let (b, mb) = w.account("Gemini", 2, MockProvider::new(&["gemini"])).await;
    // Without an order, priority 1 (Claude) would be chosen first.
    aai_workforce::set_default_fallback_order(
        &w.db,
        &[
            FallbackEntry {
                account_id: b,
                model_id: None,
            },
            FallbackEntry {
                account_id: a,
                model_id: None,
            },
        ],
    )
    .await
    .unwrap();
    mb.push(MockStep::Text("done".into()));
    let run = w.start("Write the docs", json!(null)).await;
    let report = w.engine.run(run).await.unwrap();
    assert_eq!(report.run.status, AgentStatus::Completed);
    assert_eq!(mb.requests().len(), 1);
    assert!(ma.requests().is_empty());
}
