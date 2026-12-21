//! End-to-end fallback behaviour through a real gateway with scripted mock providers.

mod common;

use aai_gateway::{
    ChatRequest, ChatResponse, Effort, EventStream, FailureClass, HealthStatus, MockProvider,
    MockStep, ModelInfo, ModelProvider, ProviderError, ProviderKind, ProviderResult, Support,
};
use aai_router::context::is_omission_marker;
use aai_router::{
    AttemptOutcome, ExclusionReason, ExhaustedReason, ManualClock, RouterConfig, RouterError,
};
use async_trait::async_trait;
use common::*;
use std::sync::Arc;
use std::time::Duration;

fn server_error() -> ProviderError {
    ProviderError::Server {
        status: 503,
        message: "overloaded".into(),
    }
}

#[tokio::test]
async fn rate_limited_account_falls_back_with_the_conversation_intact() {
    let mut env = env().await;
    let (a, provider_a) = env.mock("Account A", 1, "model-a").await;
    let (b, provider_b) = env.mock("Account B", 2, "model-b").await;
    // The provider asks for a two-minute wait: too long to sit out, so move on.
    provider_a.push(MockStep::Fail(ProviderError::RateLimited {
        retry_after: Some(Duration::from_secs(120)),
    }));

    let chat = conversation();
    let routed = env.router.chat(&request(chat.clone())).await.unwrap();

    assert_eq!(
        (routed.account_id, routed.model_id.as_str()),
        (b, "model-b")
    );
    assert_eq!(routed.omitted_messages, 0);
    assert_eq!(routed.attempts.len(), 2);
    assert_eq!(
        (routed.attempts[0].account_id, routed.attempts[0].outcome),
        (a, AttemptOutcome::Failed)
    );
    assert_eq!(
        routed.attempts[0].error_kind.as_deref(),
        Some("rate_limited")
    );
    assert_eq!(
        (routed.attempts[1].account_id, routed.attempts[1].outcome),
        (b, AttemptOutcome::Success)
    );
    assert!(
        env.clock.sleeps().is_empty(),
        "a long retry_after must not be waited out"
    );

    // The fallback account received exactly the same conversation; only the model id differs.
    let sent_a = provider_a.requests();
    let sent_b = provider_b.requests();
    assert_eq!((sent_a.len(), sent_b.len()), (1, 1));
    assert_eq!(
        sent_b[0],
        ChatRequest {
            model: "model-b".into(),
            ..chat.clone()
        }
    );
    assert_eq!(sent_b[0].messages, sent_a[0].messages);
    assert_eq!(sent_b[0].messages, chat.messages);
    assert_eq!(sent_b[0].system, chat.system);
    assert_eq!(sent_b[0].tools, chat.tools);

    // The decision was announced.
    let fallbacks = env.fallbacks();
    assert_eq!(fallbacks.len(), 1);
    let payload = &fallbacks[0].payload;
    assert_eq!(payload["from"]["account_id"], serde_json::json!(a));
    assert_eq!(payload["from"]["model"], "model-a");
    assert_eq!(payload["to"]["account_id"], serde_json::json!(b));
    assert_eq!(payload["to"]["model"], "model-b");
    assert_eq!(payload["reason"], "rate_limited");
    assert_eq!(payload["task_kind"], "rust_development");
    assert!(
        fallbacks[0].summary.contains("Account A") && fallbacks[0].summary.contains("Account B")
    );
}

#[tokio::test]
async fn quota_exhausted_account_is_skipped_while_in_cooldown() {
    let mut env = env().await;
    let (a, provider_a) = env.mock("Account A", 1, "model-a").await;
    let (b, provider_b) = env.mock("Account B", 2, "model-b").await;
    provider_a.push(MockStep::Fail(ProviderError::QuotaExhausted(
        "credit balance is zero".into(),
    )));

    let first = env.router.chat(&request(simple("one"))).await.unwrap();
    assert_eq!(first.account_id, b);
    assert_eq!(first.attempts.len(), 2);
    assert_eq!(
        first.attempts[0].error_kind.as_deref(),
        Some("quota_exhausted")
    );
    assert_eq!(
        env.gateway.account(a).await.unwrap().health.status,
        HealthStatus::Unavailable
    );
    assert_eq!(env.fallbacks().len(), 1);

    // Next request: A is known to be unavailable, so it is not even tried.
    let second = env.router.chat(&request(simple("two"))).await.unwrap();
    assert_eq!(second.account_id, b);
    assert_eq!(
        second.attempts.len(),
        1,
        "no attempt is wasted on the exhausted account"
    );
    assert_eq!(provider_a.requests().len(), 1);
    assert_eq!(provider_b.requests().len(), 2);
    assert!(
        env.fallbacks().is_empty(),
        "skipping a cooling-down account is filtering, not a fallback"
    );

    let explanation = env.router.explain(&request(simple("three"))).await.unwrap();
    assert_eq!(explanation.candidates.len(), 1);
    assert!(matches!(
        explanation.exclusions[0].reason,
        ExclusionReason::AccountCoolingDown { .. }
    ));
    assert_eq!(explanation.exclusions[0].account_id, a);

    // Once the gateway's one-hour quota cooldown has passed, A is the first choice again.
    env.clock.advance(Duration::from_secs(3601));
    let third = env.router.chat(&request(simple("four"))).await.unwrap();
    assert_eq!(third.account_id, a);
    assert_eq!(provider_a.requests().len(), 2);
}

#[tokio::test]
async fn transient_error_is_retried_on_the_same_candidate_then_succeeds() {
    let mut env = env().await;
    let (a, provider_a) = env.mock("Account A", 1, "model-a").await;
    let (_b, provider_b) = env.mock("Account B", 2, "model-b").await;
    provider_a
        .push(MockStep::Fail(server_error()))
        .push(MockStep::Fail(ProviderError::Timeout))
        .push(MockStep::Text("done".into()));

    let routed = env.router.chat(&request(conversation())).await.unwrap();
    assert_eq!(routed.account_id, a);
    assert_eq!(routed.response.text(), "done");
    let outcomes: Vec<_> = routed
        .attempts
        .iter()
        .map(|x| (x.account_id, x.outcome, x.error_kind.clone()))
        .collect();
    assert_eq!(
        outcomes,
        vec![
            (a, AttemptOutcome::Failed, Some("server".to_string())),
            (a, AttemptOutcome::Failed, Some("timeout".to_string())),
            (a, AttemptOutcome::Success, None)
        ]
    );
    // Exponential backoff with jitter disabled: 100 ms then 200 ms.
    assert_eq!(
        env.clock.sleeps(),
        vec![Duration::from_millis(100), Duration::from_millis(200)]
    );
    assert!(provider_b.requests().is_empty());
    assert!(
        env.fallbacks().is_empty(),
        "a retry on the same model is not a fallback"
    );
    // All three sends carried the same conversation.
    let sent = provider_a.requests();
    assert!(sent.iter().all(|r| r == &sent[0]));
}

#[tokio::test]
async fn a_short_retry_after_is_honoured_exactly() {
    let env = env().await;
    let (a, provider_a) = env.mock("Account A", 1, "model-a").await;
    let (_b, provider_b) = env.mock("Account B", 2, "model-b").await;
    provider_a.push(MockStep::Fail(ProviderError::RateLimited {
        retry_after: Some(Duration::from_secs(3)),
    }));

    let routed = env.router.chat(&request(simple("hi"))).await.unwrap();
    assert_eq!(routed.account_id, a);
    assert_eq!(env.clock.sleeps(), vec![Duration::from_secs(3)]);
    assert!(provider_b.requests().is_empty());
}

#[tokio::test]
async fn retries_are_limited_then_the_next_candidate_is_used() {
    let mut env = env().await;
    let (a, provider_a) = env.mock("Account A", 1, "model-a").await;
    let (b, provider_b) = env.mock("Account B", 2, "model-b").await;
    for _ in 0..10 {
        provider_a.push(MockStep::Fail(server_error()));
    }
    let routed = env.router.chat(&request(simple("hi"))).await.unwrap();
    assert_eq!(routed.account_id, b);
    // One initial try plus `max_retries_per_candidate` (2) retries on A.
    assert_eq!(provider_a.requests().len(), 3);
    assert_eq!(provider_b.requests().len(), 1);
    assert_eq!(
        routed.attempts.iter().filter(|x| x.account_id == a).count(),
        3
    );
    assert_eq!(env.fallbacks().len(), 1);
}

#[tokio::test]
async fn fatal_error_does_not_trigger_fallback() {
    let mut env = env().await;
    let (a, provider_a) = env.mock("Account A", 1, "model-a").await;
    let (_b, provider_b) = env.mock("Account B", 2, "model-b").await;
    provider_a.push(MockStep::Fail(ProviderError::InvalidRequest(
        "messages: roles must alternate".into(),
    )));

    let err = env.router.chat(&request(simple("hi"))).await.unwrap_err();
    match &err {
        RouterError::Fatal { error, attempts } => {
            assert_eq!(error.class(), FailureClass::Fatal);
            assert_eq!(attempts.len(), 1);
            assert_eq!(attempts[0].account_id, a);
            assert_eq!(attempts[0].error_kind.as_deref(), Some("invalid_request"));
        }
        other => panic!("expected Fatal, got {other:?}"),
    }
    assert!(err.to_string().contains("roles must alternate"));
    assert_eq!(provider_a.requests().len(), 1);
    assert!(
        provider_b.requests().is_empty(),
        "a bad request must not be replayed against other models"
    );
    assert!(env.fallbacks().is_empty());
    assert!(env.clock.sleeps().is_empty());
    // A bad request says nothing about the account or the model.
    assert_eq!(
        env.gateway.account(a).await.unwrap().health.status,
        HealthStatus::Healthy
    );
    assert!(env.router.model_stats(None).await.unwrap().is_empty());
    assert_eq!(aai_core::CoreError::from(err).code(), "invalid");
}

#[tokio::test]
async fn account_failure_skips_every_model_on_that_account() {
    let env = env().await;
    let provider_a = MockProvider::new(&["a-one", "a-two", "a-three"]);
    let a = env
        .connect(
            ProviderKind::Mock,
            "Account A",
            1,
            Arc::new(provider_a.clone()),
        )
        .await;
    let (b, _provider_b) = env.mock("Account B", 2, "model-b").await;
    provider_a.push(MockStep::Fail(ProviderError::Auth("key revoked".into())));

    let routed = env.router.chat(&request(simple("hi"))).await.unwrap();
    assert_eq!(routed.account_id, b);
    assert_eq!(
        provider_a.requests().len(),
        1,
        "the other two models on the revoked account must not be tried"
    );
    assert_eq!(routed.attempts.len(), 2);
    assert_eq!(routed.attempts[0].account_id, a);
}

#[tokio::test]
async fn model_incompatibility_skips_only_that_model() {
    let mut env = env().await;
    let provider_a = MockProvider::new(&["a-one", "a-two"]);
    let a = env
        .connect(
            ProviderKind::Mock,
            "Account A",
            1,
            Arc::new(provider_a.clone()),
        )
        .await;
    let (_b, provider_b) = env.mock("Account B", 2, "model-b").await;
    provider_a.push(MockStep::Fail(ProviderError::Unsupported(
        "tool calling".into(),
    )));

    let routed = env.router.chat(&request(simple("hi"))).await.unwrap();
    assert_eq!(
        routed.account_id, a,
        "the account is fine: its other model serves the request"
    );
    let sent: Vec<String> = provider_a.requests().into_iter().map(|r| r.model).collect();
    assert_eq!(sent.len(), 2);
    assert_ne!(sent[0], sent[1]);
    assert_eq!(routed.model_id, sent[1]);
    assert!(provider_b.requests().is_empty());
    assert!(
        env.clock.sleeps().is_empty(),
        "an incompatible model is not retried"
    );
    let fallbacks = env.fallbacks();
    assert_eq!(fallbacks.len(), 1);
    assert_eq!(fallbacks[0].payload["reason"], "unsupported");
    assert_eq!(
        env.gateway.account(a).await.unwrap().health.status,
        HealthStatus::Healthy
    );
}

#[tokio::test]
async fn the_attempt_cap_bounds_the_whole_loop() {
    let config = RouterConfig {
        max_attempts: 4,
        max_retries_per_candidate: 1,
        ..test_config()
    };
    let env = env_with(config).await;
    let mut providers = Vec::new();
    for i in 0..5 {
        let (_id, provider) = env
            .mock(&format!("Account {i}"), i, &format!("model-{i}"))
            .await;
        for _ in 0..10 {
            provider.push(MockStep::Fail(server_error()));
        }
        providers.push(provider);
    }

    let err = env.router.chat(&request(simple("hi"))).await.unwrap_err();
    match &err {
        RouterError::Exhausted {
            reason,
            attempts,
            last_error,
        } => {
            assert_eq!(*reason, ExhaustedReason::AttemptCap);
            assert_eq!(attempts.len(), 4);
            assert!(last_error.as_deref().unwrap().contains("overloaded"));
        }
        other => panic!("expected Exhausted, got {other:?}"),
    }
    let total_calls: usize = providers.iter().map(|p| p.requests().len()).sum();
    assert_eq!(
        total_calls, 4,
        "exactly max_attempts provider calls were made"
    );
    assert_eq!(err.attempts().len(), 4);
    assert!(
        err.to_string()
            .starts_with("the attempt limit was reached after 4 attempt(s)")
    );
}

#[tokio::test]
async fn exhausting_every_candidate_reports_all_attempts() {
    let env = env().await;
    let (a, provider_a) = env.mock("Account A", 1, "model-a").await;
    let (b, provider_b) = env.mock("Account B", 2, "model-b").await;
    provider_a.push(MockStep::Fail(ProviderError::QuotaExhausted(
        "empty".into(),
    )));
    provider_b.push(MockStep::Fail(ProviderError::Auth("bad key".into())));

    let err = env.router.chat(&request(simple("hi"))).await.unwrap_err();
    match err {
        RouterError::Exhausted {
            reason,
            attempts,
            last_error,
        } => {
            assert_eq!(reason, ExhaustedReason::AllCandidatesFailed);
            assert_eq!(
                attempts.iter().map(|x| x.account_id).collect::<Vec<_>>(),
                vec![a, b]
            );
            assert!(last_error.unwrap().contains("bad key"));
        }
        other => panic!("expected Exhausted, got {other:?}"),
    }
    // Both accounts are now cooling down: the next request has no route, and says why.
    let err = env
        .router
        .chat(&request(simple("again")))
        .await
        .unwrap_err();
    let text = err.to_string();
    assert!(matches!(err, RouterError::NoRoute(_)));
    assert!(
        text.starts_with("no model can serve this request: "),
        "{text}"
    );
    assert!(text.contains("account in cooldown until"), "{text}");
    assert_eq!(provider_a.requests().len() + provider_b.requests().len(), 2);
}

/// A provider whose every call takes a fixed amount of (manual clock) time and fails.
struct SlowFailing {
    clock: ManualClock,
    takes: Duration,
    calls: std::sync::atomic::AtomicUsize,
}

#[async_trait]
impl ModelProvider for SlowFailing {
    async fn list_models(&self) -> ProviderResult<Vec<ModelInfo>> {
        Ok(vec![model_info(
            "slow",
            Some(32_000),
            Some((0.0, 0.0)),
            Support::Yes,
        )])
    }
    async fn chat(&self, _req: &ChatRequest) -> ProviderResult<ChatResponse> {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.clock.advance(self.takes);
        Err(server_error())
    }
    async fn chat_stream(&self, _req: &ChatRequest) -> ProviderResult<EventStream> {
        Err(server_error())
    }
}

#[tokio::test]
async fn the_overall_deadline_stops_the_loop() {
    let config = RouterConfig {
        deadline: Duration::from_secs(10),
        max_attempts: 100,
        max_retries_per_candidate: 50,
        ..test_config()
    };
    let env = env_with(config).await;
    let slow = Arc::new(SlowFailing {
        clock: env.clock.clone(),
        takes: Duration::from_secs(4),
        calls: Default::default(),
    });
    env.connect(ProviderKind::Mock, "Slow", 1, slow.clone())
        .await;
    let (_b, provider_b) = env.mock("Account B", 2, "model-b").await;

    let err = env.router.chat(&request(simple("hi"))).await.unwrap_err();
    match err {
        RouterError::Exhausted {
            reason, attempts, ..
        } => {
            assert_eq!(reason, ExhaustedReason::Deadline);
            // Calls end at t=4.0, 8.1 and 12.3 s; the third ends past the 10 s deadline.
            assert_eq!(attempts.len(), 3);
        }
        other => panic!("expected Exhausted, got {other:?}"),
    }
    assert_eq!(slow.calls.load(std::sync::atomic::Ordering::SeqCst), 3);
    assert!(
        provider_b.requests().is_empty(),
        "nothing is started after the deadline"
    );
    assert_eq!(
        env.clock.sleeps(),
        vec![Duration::from_millis(100), Duration::from_millis(200)],
        "no wait is started that would cross the deadline"
    );
}

#[tokio::test]
async fn falling_back_to_a_smaller_model_trims_the_middle_of_the_conversation() {
    let env = env().await;
    let chat = long_conversation(40); // roughly 4,100 tokens
    let big = MockProvider::with_models(vec![model_info(
        "big",
        Some(100_000),
        Some((0.0, 0.0)),
        Support::Yes,
    )]);
    let small = MockProvider::with_models(vec![model_info(
        "small",
        Some(2_500),
        Some((0.0, 0.0)),
        Support::Yes,
    )]);
    env.connect(ProviderKind::Mock, "Big", 5, Arc::new(big.clone()))
        .await;
    let small_account = env
        .connect(ProviderKind::Mock, "Small", 1, Arc::new(small.clone()))
        .await;
    big.push(MockStep::Fail(ProviderError::QuotaExhausted(
        "empty".into(),
    )));

    // Despite its better priority, the small model ranks last: it cannot hold the conversation as-is.
    let explanation = env.router.explain(&request(chat.clone())).await.unwrap();
    assert_eq!(
        explanation
            .candidates
            .iter()
            .map(|c| c.model_id.as_str())
            .collect::<Vec<_>>(),
        vec!["big", "small"]
    );
    assert!(explanation.candidates[1].needs_context_fitting);

    let original = chat.clone();
    let routed = env.router.chat(&request(chat.clone())).await.unwrap();
    assert_eq!(chat, original, "the caller's request is never mutated");
    assert_eq!(routed.account_id, small_account);
    assert!(routed.omitted_messages > 0);
    assert_eq!(routed.attempts[1].omitted_messages, routed.omitted_messages);

    // The big model was sent everything.
    assert_eq!(big.requests()[0].messages, chat.messages);

    // The small model got a trimmed copy that keeps what matters.
    let sent = &small.requests()[0];
    assert!(
        sent.estimate_tokens() <= 2_500 - 200,
        "fits the window minus the output reserve: {}",
        sent.estimate_tokens()
    );
    assert_eq!(sent.system, chat.system);
    assert_eq!(sent.messages[0], chat.messages[0], "instructions kept");
    assert_eq!(
        sent.messages.last(),
        chat.messages.last(),
        "latest turn kept"
    );
    assert_eq!(
        sent.messages
            .iter()
            .filter(|m| is_omission_marker(m))
            .count(),
        1
    );
    assert!(sent.messages[1].text().contains(&format!(
        "{} earlier messages were omitted",
        routed.omitted_messages
    )));
    assert_eq!(
        sent.messages.len(),
        chat.messages.len() - routed.omitted_messages + 1
    );
}

#[tokio::test]
async fn a_context_too_long_rejection_is_retried_once_with_a_trimmed_conversation() {
    let mut env = env().await;
    // The provider does not report a context window, so the router only learns by being told.
    let unknown = MockProvider::with_models(vec![model_info(
        "mystery",
        None,
        Some((0.0, 0.0)),
        Support::Yes,
    )]);
    let a = env
        .connect(ProviderKind::Mock, "Mystery", 1, Arc::new(unknown.clone()))
        .await;
    let (_b, provider_b) = env.mock("Account B", 2, "model-b").await;
    unknown.push(MockStep::Fail(ProviderError::ContextTooLong(
        "maximum context length is 4096 tokens".into(),
    )));

    let chat = long_conversation(40);
    let routed = env.router.chat(&request(chat.clone())).await.unwrap();
    assert_eq!(routed.account_id, a);
    assert_eq!(routed.attempts.len(), 2);
    assert_eq!(
        routed.attempts[0].error_kind.as_deref(),
        Some("context_too_long")
    );
    assert_eq!(routed.attempts[0].omitted_messages, 0);
    assert!(routed.attempts[1].omitted_messages > 0);

    let sent = unknown.requests();
    assert_eq!(sent[0].messages, chat.messages);
    assert!(sent[1].estimate_tokens() as f64 <= sent[0].estimate_tokens() as f64 * 0.75);
    assert_eq!(sent[1].messages[0], chat.messages[0]);
    assert_eq!(
        sent[1]
            .messages
            .iter()
            .filter(|m| is_omission_marker(m))
            .count(),
        1
    );
    assert!(provider_b.requests().is_empty());
    assert!(env.fallbacks().is_empty());
}

#[tokio::test]
async fn a_second_context_rejection_moves_on_and_fitting_can_be_disabled() {
    let env = env().await;
    let unknown = MockProvider::with_models(vec![model_info(
        "mystery",
        None,
        Some((0.0, 0.0)),
        Support::Yes,
    )]);
    env.connect(ProviderKind::Mock, "Mystery", 1, Arc::new(unknown.clone()))
        .await;
    let (b, provider_b) = env.mock("Account B", 2, "model-b").await;
    let too_long = || MockStep::Fail(ProviderError::ContextTooLong("too long".into()));

    // Rejected again after trimming: stop trimming and use the next model, with the full conversation.
    unknown.push(too_long()).push(too_long());
    let chat = long_conversation(40);
    let routed = env.router.chat(&request(chat.clone())).await.unwrap();
    assert_eq!(routed.account_id, b);
    assert_eq!(unknown.requests().len(), 2);
    assert_eq!(provider_b.requests()[0].messages, chat.messages);
    assert_eq!(routed.omitted_messages, 0);

    // With fitting disallowed there is no trimmed retry at all.
    unknown.push(too_long());
    let mut strict = request(chat.clone());
    strict.allow_context_fitting = false;
    let routed = env.router.chat(&strict).await.unwrap();
    assert_eq!(routed.account_id, b);
    assert_eq!(unknown.requests().len(), 3);
}

#[tokio::test]
async fn an_empty_conversation_is_rejected_before_any_call() {
    let env = env().await;
    let (_a, provider_a) = env.mock("Account A", 1, "model-a").await;
    let err = env
        .router
        .chat(&request(ChatRequest::default()))
        .await
        .unwrap_err();
    assert!(matches!(err, RouterError::InvalidRequest(_)));
    assert!(provider_a.requests().is_empty());
}

#[tokio::test]
async fn a_provider_retry_after_is_carried_on_the_attempt_and_the_error() {
    let env = env().await;
    let (_a, provider_a) = env.mock("Account A", 1, "model-a").await;
    let (_b, provider_b) = env.mock("Account B", 2, "model-b").await;
    // Both rate limited, asking for waits too long to sit out.
    provider_a.push(MockStep::Fail(ProviderError::RateLimited {
        retry_after: Some(Duration::from_secs(300)),
    }));
    provider_b.push(MockStep::Fail(ProviderError::RateLimited {
        retry_after: Some(Duration::from_secs(90)),
    }));

    let err = env.router.chat(&request(simple("hi"))).await.unwrap_err();
    let attempts = err.attempts();
    assert_eq!(attempts.len(), 2);
    assert_eq!(attempts[0].retry_after_ms, Some(300_000));
    assert_eq!(attempts[1].retry_after(), Some(Duration::from_secs(90)));
    // The earliest moment any of the models tried may accept the request again.
    assert_eq!(err.retry_after(), Some(Duration::from_secs(90)));
    // It survives serialisation (attempts are shown in the UI and stored in events).
    let json = serde_json::to_value(&attempts[1]).unwrap();
    assert_eq!(json["retry_after_ms"], 90_000);
}

#[tokio::test]
async fn failures_without_a_retry_after_report_none() {
    let env = env().await;
    let (_a, provider_a) = env.mock("Account A", 1, "model-a").await;
    provider_a.push(MockStep::Fail(ProviderError::QuotaExhausted(
        "empty".into(),
    )));
    let err = env.router.chat(&request(simple("hi"))).await.unwrap_err();
    assert!(err.attempts().iter().all(|a| a.retry_after_ms.is_none()));
    assert_eq!(err.retry_after(), None);
    // Older serialised attempts, without the field, still read.
    let mut old = serde_json::to_value(&err.attempts()[0]).unwrap();
    old.as_object_mut().unwrap().remove("retry_after_ms");
    let back: aai_router::Attempt = serde_json::from_value(old).unwrap();
    assert_eq!(back.retry_after_ms, None);
}

/// A fallback model gets the nearest thinking level it has, or none.
#[tokio::test]
async fn a_fallback_model_gets_the_thinking_level_it_has() {
    let env = env().await;
    let model = |id: &str, levels: &[&str]| {
        let mut info = model_info(id, Some(32_000), Some((0.0, 0.0)), Support::Yes);
        info.details = serde_json::json!({"effort": {"supported_levels": levels}});
        MockProvider::with_models(vec![info])
    };
    let (a, b, c) = (
        model("a", &["low", "high", "max"]),
        model("b", &["low", "medium"]),
        model("c", &[]),
    );
    for (n, p) in [&a, &b, &c].into_iter().enumerate() {
        env.connect(
            ProviderKind::Mock,
            &format!("Account {n}"),
            n as i64 + 1,
            Arc::new(p.clone()),
        )
        .await;
    }
    let mut chat = simple("hello");
    chat.effort = Some(Effort::Max);
    let quota = || MockStep::Fail(ProviderError::QuotaExhausted("empty".into()));
    a.push(quota());
    b.push(quota());
    let routed = env.router.chat(&request(chat)).await.unwrap();
    assert_eq!(routed.model_id, "c");
    assert_eq!(a.requests()[0].effort, Some(Effort::Max));
    assert_eq!(b.requests()[0].effort, Some(Effort::Medium));
    assert_eq!(c.requests()[0].effort, None);
}
