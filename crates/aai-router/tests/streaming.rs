//! Streaming: fallback happens before the first event and never after it.

mod common;

use aai_gateway::{
    ChatRequest, ChatResponse, EventStream, Message, MockStep, ModelInfo, ModelProvider,
    ProviderError, ProviderKind, ProviderResult, StopReason, StreamEvent, Support, Usage,
};
use aai_router::{AttemptOutcome, ExclusionReason, RouterError};
use async_trait::async_trait;
use common::*;
use futures::StreamExt;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

/// A provider whose streams are scripted event by event, including errors.
struct ScriptedStreams {
    model: String,
    scripts: Mutex<VecDeque<Vec<ProviderResult<StreamEvent>>>>,
    calls: Mutex<Vec<ChatRequest>>,
}

impl ScriptedStreams {
    fn new(model: &str, scripts: Vec<Vec<ProviderResult<StreamEvent>>>) -> Arc<Self> {
        Arc::new(Self {
            model: model.to_string(),
            scripts: Mutex::new(scripts.into()),
            calls: Mutex::new(Vec::new()),
        })
    }
    fn calls(&self) -> usize {
        self.calls.lock().unwrap().len()
    }
}

#[async_trait]
impl ModelProvider for ScriptedStreams {
    async fn list_models(&self) -> ProviderResult<Vec<ModelInfo>> {
        Ok(vec![model_info(
            &self.model,
            Some(32_000),
            Some((0.0, 0.0)),
            Support::Yes,
        )])
    }
    async fn chat(&self, _req: &ChatRequest) -> ProviderResult<ChatResponse> {
        Err(ProviderError::Unsupported("unary chat".into()))
    }
    async fn chat_stream(&self, req: &ChatRequest) -> ProviderResult<EventStream> {
        self.calls.lock().unwrap().push(req.clone());
        let events = self.scripts.lock().unwrap().pop_front().unwrap_or_default();
        Ok(futures::stream::iter(events).boxed())
    }
}

fn delta(text: &str) -> ProviderResult<StreamEvent> {
    Ok(StreamEvent::TextDelta {
        text: text.to_string(),
    })
}

fn completed(model: &str, text: &str) -> ProviderResult<StreamEvent> {
    Ok(StreamEvent::Completed {
        response: ChatResponse {
            model: model.to_string(),
            message: Message::assistant(text),
            stop_reason: StopReason::EndTurn,
            usage: Usage {
                input_tokens: Some(12),
                output_tokens: Some(3),
                ..Default::default()
            },
        },
    })
}

async fn text_of(stream: EventStream) -> (String, Vec<ProviderResult<StreamEvent>>) {
    let events: Vec<_> = stream.collect().await;
    let text = events
        .iter()
        .filter_map(|e| {
            if let Ok(StreamEvent::TextDelta { text }) = e {
                Some(text.as_str())
            } else {
                None
            }
        })
        .collect();
    (text, events)
}

#[tokio::test]
async fn a_stream_that_fails_to_open_falls_back_before_the_first_token() {
    let mut env = env().await;
    let (a, provider_a) = env.mock("Account A", 1, "model-a").await;
    let (b, provider_b) = env.mock("Account B", 2, "model-b").await;
    provider_a.push(MockStep::Fail(ProviderError::QuotaExhausted(
        "empty".into(),
    )));
    provider_b.push(MockStep::Text("streamed from b".into()));

    let chat = conversation();
    let routed = env
        .router
        .chat_stream(&request(chat.clone()))
        .await
        .unwrap();
    assert_eq!(
        (routed.account_id, routed.model_id.as_str()),
        (b, "model-b")
    );
    assert_eq!(routed.attempts.len(), 2);
    assert_eq!(
        (routed.attempts[0].account_id, routed.attempts[0].outcome),
        (a, AttemptOutcome::Failed)
    );
    assert_eq!(routed.attempts[1].outcome, AttemptOutcome::Success);

    let (text, events) = text_of(routed.stream).await;
    assert_eq!(text, "streamed from b");
    assert!(matches!(
        events.last(),
        Some(Ok(StreamEvent::Completed { .. }))
    ));
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Ok(StreamEvent::Completed { .. })))
            .count(),
        1
    );

    // Same conversation on the fallback account, and the fallback was announced.
    assert_eq!(provider_b.requests()[0].messages, chat.messages);
    assert_eq!(env.fallbacks().len(), 1);

    // The completed stream was measured.
    let stats = env
        .router
        .model_stats(Some("rust_development"))
        .await
        .unwrap();
    assert_eq!(stats.len(), 1);
    assert_eq!(
        (stats[0].account_id, stats[0].requests, stats[0].successes),
        (b, 1, 1)
    );
    assert_eq!(stats[0].output_tokens, 8);
}

#[tokio::test]
async fn an_error_as_the_first_stream_event_still_falls_back() {
    let env = env().await;
    let flaky = ScriptedStreams::new(
        "flaky",
        vec![vec![Err(ProviderError::QuotaExhausted(
            "mid-handshake".into(),
        ))]],
    );
    let a = env
        .connect(ProviderKind::Mock, "Flaky", 1, flaky.clone())
        .await;
    let (b, _provider_b) = env.mock("Account B", 2, "model-b").await;

    let routed = env
        .router
        .chat_stream(&request(simple("hello there")))
        .await
        .unwrap();
    assert_eq!(routed.account_id, b);
    assert_eq!(routed.attempts[0].account_id, a);
    assert_eq!(
        routed.attempts[0].error_kind.as_deref(),
        Some("quota_exhausted")
    );
    assert_eq!(flaky.calls(), 1);
    let (text, _) = text_of(routed.stream).await;
    assert_eq!(text, format!("[mock:model-b] {}", aai_gateway::TRIAL_REPLY));
}

#[tokio::test]
async fn a_stream_that_closes_without_any_event_is_retried() {
    let env = env().await;
    let provider = ScriptedStreams::new("m", vec![vec![], vec![delta("ok"), completed("m", "ok")]]);
    let a = env
        .connect(ProviderKind::Mock, "A", 1, provider.clone())
        .await;

    let routed = env
        .router
        .chat_stream(&request(simple("hi")))
        .await
        .unwrap();
    assert_eq!(routed.account_id, a);
    assert_eq!(routed.attempts.len(), 2);
    assert_eq!(routed.attempts[0].error_kind.as_deref(), Some("network"));
    assert_eq!(provider.calls(), 2);
    assert_eq!(env.clock.sleeps().len(), 1);
    assert_eq!(text_of(routed.stream).await.0, "ok");
}

#[tokio::test]
async fn an_error_after_the_first_event_propagates_and_does_not_fall_back() {
    let mut env = env().await;
    let breaking = ScriptedStreams::new(
        "breaks",
        vec![vec![
            delta("partial "),
            delta("answer"),
            Err(ProviderError::Network("connection reset".into())),
        ]],
    );
    let a = env
        .connect(ProviderKind::Mock, "Breaks", 1, breaking.clone())
        .await;
    let (_b, provider_b) = env.mock("Account B", 2, "model-b").await;

    let routed = env
        .router
        .chat_stream(&request(simple("hi")))
        .await
        .unwrap();
    assert_eq!(routed.account_id, a);
    assert_eq!(routed.attempts.len(), 1);
    assert_eq!(
        routed.attempts[0].outcome,
        AttemptOutcome::Success,
        "the stream started successfully"
    );

    let (text, events) = text_of(routed.stream).await;
    assert_eq!(text, "partial answer");
    assert_eq!(events.len(), 3);
    assert_eq!(
        events[2],
        Err(ProviderError::Network("connection reset".into())),
        "the error reaches the caller unchanged"
    );
    assert!(
        provider_b.requests().is_empty(),
        "no fallback once tokens have been delivered"
    );
    assert!(env.fallbacks().is_empty());
    assert_eq!(breaking.calls(), 1);

    // The broken stream counts as a failed request for that model.
    let stats = env.router.model_stats(None).await.unwrap();
    assert_eq!((stats[0].requests, stats[0].successes), (1, 0));
}

#[tokio::test]
async fn streaming_requests_require_streaming_support() {
    let env = env().await;
    let mut info = model_info("no-stream", Some(32_000), Some((0.0, 0.0)), Support::Yes);
    info.capabilities.streaming = Support::No;
    let provider = aai_gateway::MockProvider::with_models(vec![info]);
    env.connect(ProviderKind::Mock, "A", 1, Arc::new(provider.clone()))
        .await;

    // Fine for a unary chat ...
    assert!(env.router.chat(&request(simple("hi"))).await.is_ok());
    // ... but never chosen for a stream.
    let err = match env.router.chat_stream(&request(simple("hi"))).await {
        Err(e) => e,
        Ok(_) => panic!("a model without streaming support must not be used for a stream"),
    };
    assert!(matches!(err, RouterError::NoRoute(_)));
    assert_eq!(
        err.to_string(),
        "no model can serve this request: 1 model excluded: no streaming support"
    );
    let explanation = env
        .router
        .explain_stream(&request(simple("hi")))
        .await
        .unwrap();
    assert!(matches!(
        explanation.exclusions[0].reason,
        ExclusionReason::MissingCapability { .. }
    ));
    assert_eq!(provider.requests().len(), 1);
}

#[tokio::test]
async fn a_fatal_stream_error_stops_without_fallback() {
    let env = env().await;
    let (_a, provider_a) = env.mock("Account A", 1, "model-a").await;
    let (_b, provider_b) = env.mock("Account B", 2, "model-b").await;
    provider_a.push(MockStep::Fail(ProviderError::InvalidRequest(
        "bad schema".into(),
    )));
    let err = match env.router.chat_stream(&request(simple("hi"))).await {
        Err(e) => e,
        Ok(_) => panic!("expected a fatal error"),
    };
    assert!(matches!(err, RouterError::Fatal { .. }));
    assert!(provider_b.requests().is_empty());
}
