//! Universal fallback end to end: account rotation, per-employee chains,
//! circuit breakers, switch-back, eligibility and events, through a real
//! gateway with mock providers and a manual clock.

mod common;

use aai_core::EventKind;
use aai_core::id::{AccountId, CompanyId, EmployeeId};
use aai_gateway::{MockProvider, MockStep, NewAccount, ProviderError, ProviderKind};
use aai_router::fallback::{
    BreakerScope, CandidateFilter, ChainEntry, ChoiceSource, Eligibility, FailureKind,
    FailureReport, FallbackChain,
};
use aai_router::{Candidate, ModelRef, RouterError};
use aai_storage::ts;
use async_trait::async_trait;
use common::*;
use std::sync::Arc;
use std::time::Duration;

async fn employee(env: &Env) -> EmployeeId {
    let (company, employee) = (CompanyId::new(), EmployeeId::new());
    let now = ts(aai_core::now());
    sqlx::query("INSERT INTO companies (id, name, created_at, updated_at) VALUES (?, 'Co', ?, ?)")
        .bind(company.to_string())
        .bind(&now)
        .bind(&now)
        .execute(env.db.pool())
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO employees (id, company_id, name, title, role_kind, status, created_at)
         VALUES (?, ?, 'Ada', 'Director', 'director', 'idle', ?)",
    )
    .bind(employee.to_string())
    .bind(company.to_string())
    .bind(&now)
    .execute(env.db.pool())
    .await
    .unwrap();
    employee
}

struct Accounts {
    a1: AccountId,
    a2: AccountId,
    o1: AccountId,
    p_a1: MockProvider,
}

/// A cloud API account (with a key, as cloud accounts require) served by a mock.
async fn cloud(
    env: &Env,
    kind: ProviderKind,
    name: &str,
    priority: i64,
    p: &MockProvider,
) -> AccountId {
    let account = env
        .gateway
        .add_account(NewAccount {
            provider: kind,
            display_name: name.to_string(),
            base_url: Some("http://127.0.0.1:9/v1".to_string()),
            api_key: Some("test-key".to_string()),
            account_group: None,
            priority: Some(priority),
            monthly_limit_usd: None,
        })
        .await
        .unwrap();
    env.gateway
        .install_provider(account.id, Arc::new(p.clone()));
    env.gateway.discover_models(account.id).await.unwrap();
    account.id
}

/// Two Anthropic accounts offering "claude" and one OpenAI account offering "gpt".
async fn accounts(env: &Env) -> Accounts {
    let p_a1 = MockProvider::new(&["claude"]);
    let a1 = cloud(env, ProviderKind::Anthropic, "Anthropic 1", 1, &p_a1).await;
    let o1 = cloud(
        env,
        ProviderKind::OpenAi,
        "OpenAI",
        2,
        &MockProvider::new(&["gpt"]),
    )
    .await;
    let a2 = cloud(
        env,
        ProviderKind::Anthropic,
        "Anthropic 2",
        3,
        &MockProvider::new(&["claude"]),
    )
    .await;
    Accounts { a1, a2, o1, p_a1 }
}

fn chain(acc: &Accounts) -> FallbackChain {
    FallbackChain::new(vec![
        ChainEntry::model("claude").on_account(acc.a1),
        ChainEntry::model("gpt").on_account(acc.o1),
    ])
}

fn rate_limited(secs: u64) -> FailureReport {
    FailureReport::from(&ProviderError::RateLimited {
        retry_after: Some(Duration::from_secs(secs)),
    })
}

#[tokio::test]
async fn chat_rotates_to_the_same_model_on_another_account_before_changing_model() {
    let env = env().await;
    let acc = accounts(&env).await;
    acc.p_a1.push(MockStep::Fail(ProviderError::RateLimited {
        retry_after: Some(Duration::from_secs(120)),
    }));
    let mut req = request(simple("hi"));
    req.preferences.pinned_account = Some(acc.a1);
    let routed = env.router.chat(&req).await.unwrap();
    assert_eq!(routed.attempts[0].account_id, acc.a1);
    assert_eq!(
        (routed.account_id, routed.model_id.as_str()),
        (acc.a2, "claude"),
        "another Anthropic account serves claude before OpenAI is tried"
    );
    // The failing model rests for the provider's retry-after.
    let open = env.router.breakers().await.unwrap();
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].scope, BreakerScope::Model);
    assert_eq!(open[0].account_id, Some(acc.a1));
    assert_eq!(open[0].retry_after_ms, Some(120_000));
}

#[tokio::test]
async fn an_employee_rotates_falls_back_and_switches_back_by_itself() {
    let mut env = env().await;
    let acc = accounts(&env).await;
    let ada = employee(&env).await;
    let chain = chain(&acc);
    let req = request(simple("work"));

    let d = env
        .router
        .choose_for_employee(ada, &chain, &req, &[])
        .await
        .unwrap();
    assert_eq!(d.choice.candidate.account_id, acc.a1);
    assert!(d.state.is_none());

    // Setup published one "now healthy" event per account; start clean.
    drain(&mut env, EventKind::AccountHealthChanged);

    // Account 1's key is rejected: never retried, the owner is told.
    let auth = FailureReport::from(&ProviderError::Auth("revoked".into()));
    env.router
        .record_failure(&ModelRef::new(acc.a1, "claude"), &auth)
        .await
        .unwrap();
    let told = drain(&mut env, EventKind::AccountHealthChanged);
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].payload["needs_owner"], true);
    assert_eq!(told[0].payload["source"], "router_breaker");

    let d = env
        .router
        .choose_for_employee(ada, &chain, &req, &[])
        .await
        .unwrap();
    assert_eq!(
        (d.choice.candidate.account_id, d.choice.source),
        (acc.a2, ChoiceSource::Chain(0))
    );
    assert!(d.choice.rotated_account);
    assert!(
        d.state.is_none(),
        "same model on another account is not a fallback"
    );

    // Account 2 is rate limited too: the employee moves to the next step.
    env.router
        .record_failure(&ModelRef::new(acc.a2, "claude"), &rate_limited(60))
        .await
        .unwrap();
    let d = env
        .router
        .choose_for_employee(ada, &chain, &req, &[])
        .await
        .unwrap();
    assert_eq!(d.choice.candidate.account_id, acc.o1);
    let state = d.state.unwrap();
    let since = state.since;
    assert!(state.reason.contains("claude"), "{}", state.reason);
    let status = env.router.fallback_status(ada).await.unwrap().unwrap();
    assert_eq!(status.current, ModelRef::new(acc.o1, "gpt"));
    let switches = drain(&mut env, EventKind::ModelFallback);
    assert_eq!(switches.len(), 1);
    assert_eq!(switches[0].payload["phase"], "entered");
    assert!(switches[0].summary.starts_with("Switched from claude"));

    // The rate limit lapses: the next turn goes back to claude by itself...
    env.clock.advance(Duration::from_secs(61));
    let d = env
        .router
        .choose_for_employee(ada, &chain, &req, &[])
        .await
        .unwrap();
    assert_eq!(
        (d.choice.candidate.account_id, d.choice.source),
        (acc.a2, ChoiceSource::Chain(0))
    );
    // ...but the fallback only ends when that real request succeeds.
    assert_eq!(d.state.as_ref().map(|s| s.since), Some(since));
    let ended = env
        .router
        .record_success(Some(ada), &ModelRef::new(acc.a2, "claude"))
        .await
        .unwrap();
    assert_eq!(ended.map(|s| s.since), Some(since));
    assert!(env.router.fallback_status(ada).await.unwrap().is_none());
    let back = drain(&mut env, EventKind::ModelFallback);
    assert_eq!(back.len(), 1);
    assert_eq!(back[0].payload["phase"], "recovered");
    // Account 1 still waits for the owner.
    let open = env.router.breakers().await.unwrap();
    assert!(
        open.iter()
            .any(|b| b.account_id == Some(acc.a1) && b.needs_owner)
    );
    env.router.clear_account_breakers(acc.a1).await.unwrap();
    let d = env
        .router
        .choose_for_employee(ada, &chain, &req, &[])
        .await
        .unwrap();
    assert_eq!(d.choice.candidate.account_id, acc.a1);
}

#[tokio::test]
async fn a_half_open_breaker_lets_only_one_real_trial_through() {
    let env = env().await;
    let acc = accounts(&env).await;
    let (ada, bob) = (employee(&env).await, employee(&env).await);
    let chain = FallbackChain::new(vec![ChainEntry::model("gpt")]);
    let req = request(simple("work"));
    env.router
        .record_failure(&ModelRef::new(acc.o1, "gpt"), &rate_limited(10))
        .await
        .unwrap();
    env.clock.advance(Duration::from_secs(11));
    let first = env
        .router
        .choose_for_employee(ada, &chain, &req, &[])
        .await
        .unwrap();
    assert_eq!(first.choice.candidate.account_id, acc.o1, "the trial");
    let second = env
        .router
        .choose_for_employee(bob, &chain, &req, &[])
        .await
        .unwrap();
    assert_ne!(
        second.choice.candidate.model_id, "gpt",
        "no second trial while the first is pending"
    );
}

#[tokio::test]
async fn nothing_left_is_an_explicit_list_of_every_option() {
    let env = env().await;
    let acc = accounts(&env).await;
    let ada = employee(&env).await;
    let exclusive = FallbackChain {
        only_listed: true,
        ..chain(&acc)
    };
    let tried = [
        ModelRef::new(acc.a1, "claude"),
        ModelRef::new(acc.o1, "gpt"),
    ];
    env.router
        .record_failure(&ModelRef::new(acc.a2, "claude"), &rate_limited(60))
        .await
        .unwrap();
    let err = env
        .router
        .choose_for_employee(ada, &exclusive, &request(simple("x")), &tried)
        .await
        .unwrap_err();
    let RouterError::OptionsExhausted(e) = &err else {
        panic!("unexpected {err}")
    };
    assert_eq!(e.options.len(), 3);
    let text = err.to_string();
    assert!(text.starts_with("all options exhausted"), "{text}");
    assert!(text.contains("already failed for this work") && text.contains("rate limit"));
}

struct DirectorsNeedClaude;

#[async_trait]
impl CandidateFilter for DirectorsNeedClaude {
    async fn check(&self, _: EmployeeId, c: &Candidate) -> Result<Eligibility, String> {
        Ok(if c.model_id == "claude" {
            Eligibility::Eligible
        } else {
            Eligibility::NotEligible {
                reasons: vec!["too weak to lead a department".into()],
            }
        })
    }
}

#[tokio::test]
async fn a_filter_refusing_every_usable_option_waits_for_the_owner() {
    let env = env().await;
    let acc = accounts(&env).await;
    let ada = employee(&env).await;
    let router = env
        .router
        .clone()
        .with_candidate_filter(Arc::new(DirectorsNeedClaude));
    let req = request(simple("lead"));
    let tried = [
        ModelRef::new(acc.a1, "claude"),
        ModelRef::new(acc.a2, "claude"),
    ];
    let err = router
        .choose_for_employee(ada, &chain(&acc), &req, &tried)
        .await
        .unwrap_err();
    assert!(matches!(err, RouterError::NoEligibleOption(_)), "{err}");
    assert!(err.to_string().contains("waiting for the owner"));
    assert!(err.to_string().contains("too weak"));
    assert_eq!(aai_core::CoreError::from(err).code(), "approval_required");
}

#[tokio::test]
async fn the_global_default_chain_applies_when_no_chain_is_supplied() {
    let env = env().await;
    let acc = accounts(&env).await;
    assert!(
        env.router
            .default_fallback_chain()
            .await
            .unwrap()
            .entries
            .is_empty()
    );
    let default = FallbackChain::new(vec![ChainEntry::provider(ProviderKind::OpenAi)]);
    env.router
        .set_default_fallback_chain(&default)
        .await
        .unwrap();
    assert_eq!(env.router.effective_chain(None).await.unwrap(), default);
    let own = chain(&acc);
    assert_eq!(env.router.effective_chain(Some(&own)).await.unwrap(), own);
    let empty = FallbackChain::default();
    assert_eq!(
        env.router.effective_chain(Some(&empty)).await.unwrap(),
        default
    );
    let ada = employee(&env).await;
    let d = env
        .router
        .choose_for_employee(ada, &default, &request(simple("x")), &[])
        .await
        .unwrap();
    assert_eq!(d.choice.candidate.account_id, acc.o1);
}

#[tokio::test]
async fn failures_for_a_removed_account_are_ignored_explicitly() {
    let env = env().await;
    let gone = ModelRef::new(AccountId::new(), "m");
    let report = FailureReport::new(FailureKind::Outage, "down");
    assert!(
        env.router
            .record_failure(&gone, &report)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        env.router
            .record_success(None, &gone)
            .await
            .unwrap()
            .is_none()
    );
}

fn drain(env: &mut Env, kind: EventKind) -> Vec<aai_core::Event> {
    let mut out = Vec::new();
    while let Ok(e) = env.events.try_recv() {
        if e.kind == kind {
            out.push(e);
        }
    }
    out
}
