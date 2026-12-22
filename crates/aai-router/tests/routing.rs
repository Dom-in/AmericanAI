//! End-to-end routing decisions: requirements, preferences, policies,
//! spend limits, explanations and performance statistics.

mod common;

use aai_gateway::{
    ContentPart, Effort, Message, MockProvider, MockStep, ModelOverrides, ProviderError,
    ProviderKind, Role, Support,
};
use aai_router::{
    Complexity, ExclusionReason, ModelPreferences, ModelRef, Objective, RouterError, RoutingPolicy,
    RoutingRequest,
};
use common::*;
use std::sync::Arc;

fn vision_chat() -> aai_gateway::ChatRequest {
    let mut chat = simple("What is in this screenshot?");
    chat.messages.push(Message {
        role: Role::User,
        content: vec![ContentPart::Image {
            media_type: "image/png".into(),
            data: "iVBORw0KGgo=".into(),
        }],
    });
    chat
}

#[tokio::test]
async fn a_vision_request_is_never_routed_to_a_non_vision_model() {
    let env = env().await;
    let blind = MockProvider::with_models(vec![model_info(
        "text-only",
        Some(32_000),
        Some((0.0, 0.0)),
        Support::No,
    )]);
    let sighted = MockProvider::with_models(vec![model_info(
        "sees",
        Some(32_000),
        Some((0.0, 0.0)),
        Support::Yes,
    )]);
    // The text-only account has the better priority and would win a text request.
    let blind_account = env
        .connect(ProviderKind::Mock, "Text only", 1, Arc::new(blind.clone()))
        .await;
    let sighted_account = env
        .connect(ProviderKind::Mock, "Sighted", 50, Arc::new(sighted.clone()))
        .await;

    assert_eq!(
        env.router
            .chat(&request(simple("plain text")))
            .await
            .unwrap()
            .account_id,
        blind_account
    );

    for _ in 0..3 {
        let routed = env.router.chat(&request(vision_chat())).await.unwrap();
        assert_eq!(routed.account_id, sighted_account);
        assert_eq!(routed.attempts.len(), 1);
    }
    assert_eq!(
        blind.requests().len(),
        1,
        "only the text request reached the text-only model"
    );
    assert!(blind.requests().iter().all(|r| !r.needs_vision()));

    // Even when the only vision model fails, the image is not sent to the text-only model.
    sighted.push(MockStep::Fail(ProviderError::QuotaExhausted(
        "empty".into(),
    )));
    let err = env.router.chat(&request(vision_chat())).await.unwrap_err();
    assert!(matches!(err, RouterError::Exhausted { .. }));
    assert_eq!(blind.requests().len(), 1);

    // And with the vision account cooling down, the explanation names both filters.
    let err = env.router.chat(&request(vision_chat())).await.unwrap_err();
    let text = err.to_string();
    assert!(
        text.contains("1 model excluded: no vision support"),
        "{text}"
    );
    assert!(
        text.contains("1 excluded: account in cooldown until"),
        "{text}"
    );
}

#[tokio::test]
async fn local_only_is_honoured_directly_and_through_the_policy_preset() {
    let env = env().await;
    let cloud = MockProvider::new(&["cloud-model"]);
    // `Custom` is a non-local provider kind; the mock stands in for its endpoint.
    let cloud_account = env
        .connect(ProviderKind::Custom, "Cloud", 1, Arc::new(cloud.clone()))
        .await;
    let local = MockProvider::new(&["local-model"]);
    let local_account = env
        .connect(ProviderKind::Ollama, "Local", 50, Arc::new(local.clone()))
        .await;

    assert_eq!(
        env.router
            .chat(&request(simple("anything")))
            .await
            .unwrap()
            .account_id,
        cloud_account
    );

    let mut direct = request(simple("private notes"));
    direct.preferences.local_only = true;
    assert_eq!(
        env.router.chat(&direct).await.unwrap().account_id,
        local_account
    );

    let via_policy = env
        .router
        .apply_policy(
            RoutingPolicy::LOCAL_ONLY,
            request(simple("more private notes")),
        )
        .await
        .unwrap();
    assert_eq!(
        env.router.chat(&via_policy).await.unwrap().account_id,
        local_account
    );
    assert_eq!(cloud.requests().len(), 1);

    // If the local model fails, a local-only request fails rather than leaking to the cloud.
    local.push(MockStep::Fail(ProviderError::Auth("no".into())));
    let err = env.router.chat(&direct).await.unwrap_err();
    assert!(matches!(err, RouterError::Exhausted { .. }));
    assert_eq!(cloud.requests().len(), 1);

    let explanation = env.router.explain(&direct).await.unwrap();
    assert!(explanation.candidates.is_empty());
    assert!(
        explanation
            .exclusions
            .iter()
            .any(|e| e.reason == ExclusionReason::NotLocal)
    );
    assert!(explanation.chosen.is_none());
    assert!(
        explanation
            .summary
            .starts_with("no model can serve this request")
    );
}

#[tokio::test]
async fn cost_cap_is_honoured_and_unknown_price_is_not_treated_as_free() {
    let env = env().await;
    let provider = MockProvider::with_models(vec![
        model_info("pricey", Some(32_000), Some((500.0, 1_000.0)), Support::Yes),
        model_info("cheap", Some(32_000), Some((0.5, 1.0)), Support::Yes),
        model_info("free", Some(32_000), Some((0.0, 0.0)), Support::Yes),
        model_info("unpriced", Some(32_000), None, Support::Yes),
    ]);
    env.connect(ProviderKind::Custom, "Cloud", 1, Arc::new(provider.clone()))
        .await;

    // Cheapest: free, then cheap, then the unknown price - which is not assumed to be zero - then pricey.
    let cheapest = request(simple("classify this")).with_objective(Objective::Cheapest);
    let explanation = env.router.explain(&cheapest).await.unwrap();
    let order: Vec<&str> = explanation
        .candidates
        .iter()
        .map(|c| c.model_id.as_str())
        .collect();
    assert_eq!(order, vec!["free", "cheap", "unpriced", "pricey"]);
    let unpriced = &explanation.candidates[2];
    assert_eq!(unpriced.estimated_cost_usd, None);
    assert!(unpriced.breakdown.cost < explanation.candidates[1].breakdown.cost);
    assert_eq!(env.router.chat(&cheapest).await.unwrap().model_id, "free");

    // A cap removes the model known to exceed it. 1024 reserved output tokens at $1000/Mtok is about $1.02.
    let mut capped = cheapest.clone();
    capped.preferences.max_cost_per_request_usd = Some(0.05);
    capped.preferences.excluded_models = vec!["free".into()];
    let explanation = env.router.explain(&capped).await.unwrap();
    assert_eq!(
        explanation
            .candidates
            .iter()
            .map(|c| c.model_id.as_str())
            .collect::<Vec<_>>(),
        vec!["cheap", "unpriced"]
    );
    assert!(
        explanation
            .exclusions
            .iter()
            .any(|e| e.model_id == "pricey"
                && matches!(e.reason, ExclusionReason::OverCostCap { .. }))
    );
    assert_eq!(env.router.chat(&capped).await.unwrap().model_id, "cheap");
    assert!(provider.requests().iter().all(|r| r.model != "pricey"));
}

#[tokio::test]
async fn the_monthly_spend_limit_takes_an_account_out_of_rotation() {
    let env = env().await;
    // Each mock response reports 8 output tokens: at $1,000,000 per Mtok that is $8 per request.
    let metered = MockProvider::with_models(vec![model_info(
        "metered",
        Some(32_000),
        Some((0.0, 1_000_000.0)),
        Support::Yes,
    )]);
    let limited = env
        .connect_limited(
            ProviderKind::Custom,
            "Limited",
            1,
            Some(10.0),
            Arc::new(metered.clone()),
        )
        .await;
    let backup = env
        .connect(
            ProviderKind::Ollama,
            "Backup",
            50,
            Arc::new(MockProvider::new(&["backup-model"])),
        )
        .await;

    // "Best" ignores price, so the account with the better priority is used while it is allowed.
    let ask = |text: &str| request(simple(text)).with_objective(Objective::Best);
    assert_eq!(
        env.router.chat(&ask("one")).await.unwrap().account_id,
        limited
    ); // $8 spent
    assert_eq!(
        env.router.chat(&ask("two")).await.unwrap().account_id,
        limited
    ); // $16 spent
    let third = env.router.chat(&ask("three")).await.unwrap();
    assert_eq!(
        third.account_id, backup,
        "the limit is reached: the limited account is no longer used"
    );
    assert_eq!(third.attempts.len(), 1);
    assert_eq!(metered.requests().len(), 2);

    let explanation = env.router.explain(&ask("four")).await.unwrap();
    assert!(matches!(
        explanation.exclusions[0].reason,
        ExclusionReason::MonthlyLimitReached { limit_usd, spent_usd } if limit_usd == 10.0 && (spent_usd - 16.0).abs() < 1e-9
    ));

    // The router's own statistics recorded the same real cost.
    let stats = env
        .router
        .model_stats(Some("rust_development"))
        .await
        .unwrap();
    let metered_stats = stats.iter().find(|s| s.account_id == limited).unwrap();
    assert!((metered_stats.known_cost_usd - 16.0).abs() < 1e-9);
}

#[tokio::test]
async fn explain_ranks_and_explains_without_sending_anything() {
    let env = env().await;
    let provider = MockProvider::new(&["light", "strong"]);
    let account = env
        .connect(ProviderKind::Mock, "A", 1, Arc::new(provider.clone()))
        .await;
    env.gateway
        .set_model_overrides(
            account,
            "strong",
            &ModelOverrides {
                tier: Some(4),
                strengths: vec!["rust".into()],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    env.gateway
        .set_model_overrides(
            account,
            "light",
            &ModelOverrides {
                tier: Some(1),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    let hard = request(conversation()).with_complexity(Complexity::Complex);
    let explanation = env.router.explain(&hard).await.unwrap();
    assert!(
        provider.requests().is_empty(),
        "explain must not send a request"
    );
    assert_eq!(explanation.task_kind, "rust_development");
    assert_eq!(explanation.chosen, Some(ModelRef::new(account, "strong")));
    assert_eq!(explanation.candidates.len(), 2);
    let top = &explanation.candidates[0];
    assert_eq!(top.tier, Some(4));
    assert!(top.breakdown.tier_fit > explanation.candidates[1].breakdown.tier_fit);
    assert_eq!(top.breakdown.strengths, 1.0);
    assert!(top.reasons.iter().any(|r| r.contains("tier 4 matches")));
    assert!(
        explanation
            .requirements
            .capabilities
            .contains(&aai_router::Capability::Tools),
        "tools are required because the request defines tools"
    );
    assert!(
        explanation.summary.starts_with("Would use strong on \"A\""),
        "{}",
        explanation.summary
    );

    // The chat follows the explanation, and trivial work goes to the light model instead.
    assert_eq!(env.router.chat(&hard).await.unwrap().model_id, "strong");
    let trivial =
        RoutingRequest::new(simple("say hi"), "greeting").with_complexity(Complexity::Trivial);
    assert_eq!(env.router.chat(&trivial).await.unwrap().model_id, "light");

    // The explanation is serialisable for the UI.
    let json = serde_json::to_value(&explanation).unwrap();
    assert!(json["candidates"][0]["breakdown"]["weights"]["tier_fit"].is_number());
}

#[tokio::test]
async fn pinned_and_disabled_models_are_respected() {
    let env = env().await;
    let provider = MockProvider::new(&["a", "b", "c"]);
    let account = env
        .connect(ProviderKind::Mock, "A", 1, Arc::new(provider.clone()))
        .await;

    let mut pinned = request(simple("hi"));
    pinned.preferences = ModelPreferences {
        pinned_model: Some("c".into()),
        ..Default::default()
    };
    assert_eq!(env.router.chat(&pinned).await.unwrap().model_id, "c");

    // The pin is a first choice, not a cage: when it fails the next model serves the request.
    provider.push(MockStep::Fail(ProviderError::ModelNotFound("c".into())));
    let routed = env.router.chat(&pinned).await.unwrap();
    assert_eq!(routed.attempts[0].model_id, "c");
    assert_eq!(routed.model_id, "a");

    env.gateway
        .set_model_overrides(
            account,
            "a",
            &ModelOverrides {
                disabled: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        env.router
            .chat(&request(simple("hi")))
            .await
            .unwrap()
            .model_id,
        "b"
    );
}

#[tokio::test]
async fn outcomes_are_recorded_and_verified_feedback_changes_the_ranking_past_the_threshold() {
    let env = env().await;
    let (_a, _pa) = env.mock("A", 1, "model-a").await;
    let (_b, _pb) = env.mock("B", 1, "model-b").await;
    let req = || RoutingRequest::new(simple("review this diff"), "Code_Review");

    let first = env.router.explain(&req()).await.unwrap().chosen.unwrap();
    let routed = env.router.chat(&req()).await.unwrap();
    assert_eq!(
        ModelRef::new(routed.account_id, routed.model_id.clone()),
        first
    );

    // The request was measured under the normalised task kind.
    let stats = env.router.model_stats(Some("code_review")).await.unwrap();
    assert_eq!(stats.len(), 1);
    assert_eq!(
        (
            stats[0].requests,
            stats[0].successes,
            stats[0].output_tokens
        ),
        (1, 1, 8)
    );
    assert!(stats[0].input_tokens > 0);
    assert_eq!(stats[0].known_cost_usd, 0.0);
    assert!(
        env.router
            .model_stats(Some("other"))
            .await
            .unwrap()
            .is_empty()
    );

    // The task engine reports that this model's work keeps failing verification.
    let threshold = env.router.config().selection.min_samples;
    for _ in 0..threshold - 1 {
        env.router
            .record_task_outcome(&first, "code_review", false)
            .await
            .unwrap();
    }
    assert_eq!(
        env.router.explain(&req()).await.unwrap().chosen.unwrap(),
        first,
        "below the sample threshold feedback does not move the ranking"
    );

    env.router
        .record_task_outcome(&first, "code_review", false)
        .await
        .unwrap();
    let after = env.router.explain(&req()).await.unwrap();
    assert_ne!(
        after.chosen.clone().unwrap(),
        first,
        "at the threshold, repeatedly failed verification demotes the model"
    );
    let demoted = after
        .candidates
        .iter()
        .find(|c| c.model_ref() == first)
        .unwrap();
    assert!(demoted.breakdown.reliability < 0.5);
    assert!(
        demoted
            .reasons
            .iter()
            .any(|r| r.contains("verified results passed review"))
    );
    let stats = env.router.model_stats(Some("code_review")).await.unwrap();
    assert_eq!(
        stats.iter().map(|s| s.verified_failures).sum::<u64>(),
        threshold
    );

    // Other kinds of work are unaffected by code-review feedback.
    let other = RoutingRequest::new(simple("summarise"), "research");
    assert_eq!(
        env.router.explain(&other).await.unwrap().chosen.unwrap(),
        first
    );

    // Feedback for an account that no longer exists is an error, not a silent no-op.
    let ghost = ModelRef::new(aai_core::id::AccountId::new(), "ghost");
    assert!(matches!(
        env.router
            .record_task_outcome(&ghost, "code_review", true)
            .await,
        Err(RouterError::Gateway(_))
    ));
}

#[tokio::test]
async fn failed_attempts_count_against_the_model_but_account_failures_do_not() {
    let env = env().await;
    let (a, provider_a) = env.mock("A", 1, "model-a").await;
    let (b, provider_b) = env.mock("B", 2, "model-b").await;
    provider_a.push(MockStep::Fail(ProviderError::Server {
        status: 500,
        message: "boom".into(),
    }));
    provider_b.push(MockStep::Fail(ProviderError::QuotaExhausted(
        "empty".into(),
    )));

    // A: one server error then success.
    env.router.chat(&request(simple("one"))).await.unwrap();
    let stats = env.router.model_stats(None).await.unwrap();
    let of = |id| stats.iter().find(|s| s.account_id == id);
    assert_eq!(of(a).map(|s| (s.requests, s.successes)), Some((2, 1)));
    assert!(of(b).is_none());

    // B's quota failure is an account matter: tracked by health, not by model statistics.
    let mut only_b = request(simple("two"));
    only_b.preferences.excluded_accounts = vec![a];
    assert!(env.router.chat(&only_b).await.is_err());
    assert!(
        env.router
            .model_stats(None)
            .await
            .unwrap()
            .iter()
            .all(|s| s.account_id != b)
    );
}

#[tokio::test]
async fn custom_policies_are_stored_and_applied() {
    let env = env().await;
    let (a, _pa) = env.mock("A", 1, "model-a").await;
    let (b, _pb) = env.mock("B", 2, "model-b").await;

    let policy = RoutingPolicy::custom(
        "avoid-a",
        "Avoid A",
        Objective::Cheapest,
        ModelPreferences {
            excluded_accounts: vec![a],
            ..Default::default()
        },
    );
    env.router.policies().save(policy).await.unwrap();
    assert_eq!(env.router.policies().list().await.unwrap().len(), 6);

    let req = env
        .router
        .apply_policy("avoid-a", request(simple("hi")))
        .await
        .unwrap();
    assert_eq!(req.objective, Objective::Cheapest);
    assert_eq!(env.router.chat(&req).await.unwrap().account_id, b);
    assert!(matches!(
        env.router
            .apply_policy("missing", request(simple("hi")))
            .await,
        Err(RouterError::PolicyNotFound(_))
    ));
}

#[tokio::test]
async fn no_route_when_nothing_is_connected() {
    let env = env().await;
    let err = env.router.chat(&request(simple("hi"))).await.unwrap_err();
    assert!(matches!(err, RouterError::NoRoute(_)));
    assert!(err.to_string().contains("no models are registered"));
}

/// The cost ceiling counts the output a request may really produce: what a
/// thinking level allows, and the limit Anthropic is always sent.
#[tokio::test]
async fn the_cost_ceiling_counts_the_output_a_level_or_anthropic_allows() {
    let env = env().await;
    // $10 per million output tokens: 1,024 cost about $0.01, 8,192 about
    // $0.08 and 64,000 about $0.64.
    let priced = |id: &str| {
        MockProvider::with_models(vec![model_info(
            id,
            Some(1_000_000),
            Some((0.0, 10.0)),
            Support::Yes,
        )])
    };
    for (kind, id, priority) in [
        (ProviderKind::OpenAi, "gpt", 1),
        (ProviderKind::Anthropic, "claude", 2),
    ] {
        let account = env
            .gateway
            .add_account(aai_gateway::NewAccount {
                provider: kind,
                display_name: id.into(),
                // Never contacted: the provider is replaced by a mock.
                base_url: Some("http://127.0.0.1:9/v1".into()),
                api_key: Some("test-key".into()),
                account_group: None,
                priority: Some(priority),
                monthly_limit_usd: None,
            })
            .await
            .unwrap();
        env.gateway
            .install_provider(account.id, Arc::new(priced(id)));
        env.gateway.discover_models(account.id).await.unwrap();
    }
    let ask = |effort: Option<Effort>, ceiling: f64| {
        let mut chat = simple("hello");
        chat.effort = effort;
        let mut r = request(chat);
        r.preferences.max_cost_per_request_usd = Some(ceiling);
        r
    };
    let models = |r: RoutingRequest| {
        let router = env.router.clone();
        async move {
            router
                .explain(&r)
                .await
                .unwrap()
                .candidates
                .into_iter()
                .map(|c| c.model_id)
                .collect::<Vec<_>>()
        }
    };
    // No level: under a ceiling every model is sent 8,192 and that is
    // counted, so a $0.05 ceiling leaves none and a $0.10 one both.
    assert!(models(ask(None, 0.05)).await.is_empty());
    assert_eq!(models(ask(None, 0.10)).await, ["gpt", "claude"]);
    // At max every model may write 64,000 tokens: nothing fits.
    assert!(models(ask(Some(Effort::Max), 0.10)).await.is_empty());
    assert!(
        env.router
            .chat(&ask(Some(Effort::Max), 0.10))
            .await
            .is_err()
    );
}

/// Under a cost ceiling the model is sent the output limit that was counted:
/// the level's, else 8,192, never above the model's own. Without a ceiling,
/// or with the request's own limit, the request is sent as it was.
#[tokio::test]
async fn a_cost_ceiling_sends_the_output_limit_it_counted() {
    let env = env().await;
    let mut small = model_info("small", Some(1_000_000), Some((0.0, 1.0)), Support::Yes);
    small.max_output_tokens = Some(4_000);
    let big = model_info("big", Some(1_000_000), Some((0.0, 1.0)), Support::Yes);
    let mock = MockProvider::with_models(vec![small, big]);
    let account = env
        .gateway
        .add_account(aai_gateway::NewAccount {
            provider: ProviderKind::OpenAi,
            display_name: "priced".into(),
            // Never contacted: the provider is replaced by a mock.
            base_url: Some("http://127.0.0.1:9/v1".into()),
            api_key: Some("test-key".into()),
            account_group: None,
            priority: None,
            monthly_limit_usd: None,
        })
        .await
        .unwrap();
    env.gateway
        .install_provider(account.id, Arc::new(mock.clone()));
    env.gateway.discover_models(account.id).await.unwrap();

    let send = |model: &str, effort: Option<Effort>, own: Option<u32>, ceiling: Option<f64>| {
        let mut chat = simple("hello");
        chat.effort = effort;
        chat.max_tokens = own;
        let mut r = request(chat);
        r.preferences.pinned_model = Some(model.into());
        r.preferences.max_cost_per_request_usd = ceiling;
        let (router, mock) = (env.router.clone(), mock.clone());
        async move {
            router.chat(&r).await.unwrap();
            mock.requests().last().unwrap().max_tokens
        }
    };
    assert_eq!(send("big", None, None, Some(1.0)).await, Some(8192));
    assert_eq!(
        send("big", Some(Effort::High), None, Some(1.0)).await,
        Some(32_000)
    );
    // Never above what the model gives in one answer.
    assert_eq!(
        send("small", Some(Effort::High), None, Some(1.0)).await,
        Some(4_000)
    );
    // The request's own limit is left as it is.
    assert_eq!(
        send("big", Some(Effort::High), Some(700), Some(1.0)).await,
        Some(700)
    );
    // No ceiling: nothing is added.
    assert_eq!(send("big", None, None, None).await, None);
    assert_eq!(send("big", Some(Effort::High), None, None).await, None);
}

#[tokio::test]
async fn practice_mode_never_takes_over_from_a_real_ai() {
    let env = env().await;
    let (practice, answers) = env.mock("Practice", 1, "practice").await;
    assert_eq!(
        env.router
            .chat(&request(simple("hello")))
            .await
            .unwrap()
            .account_id,
        practice,
        "alone, practice mode answers"
    );

    let down = MockProvider::with_models(vec![model_info(
        "real",
        Some(32_000),
        Some((0.0, 0.0)),
        Support::No,
    )]);
    for _ in 0..8 {
        down.push(MockStep::Fail(ProviderError::Auth("bad key".into())));
    }
    env.connect(ProviderKind::Ollama, "Real", 50, Arc::new(down))
        .await;
    env.router
        .chat(&request(simple("hello")))
        .await
        .expect_err("the real AI failed, so nobody answers");
    assert_eq!(answers.requests().len(), 1, "practice mode was not asked");

    // Whoever the owner put on practice mode stays on it.
    let mut chosen = request(simple("hello"));
    chosen.preferences.pinned_account = Some(practice);
    assert_eq!(env.router.chat(&chosen).await.unwrap().account_id, practice);
}
