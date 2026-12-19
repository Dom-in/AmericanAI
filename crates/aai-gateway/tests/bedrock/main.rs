//! Bedrock adapter contract tests against a loopback stand-in server that
//! speaks the Converse JSON API, AWS event-stream framing and AWS error
//! shapes. Never calls AWS.

mod errors;
mod server;

use aai_gateway::providers::bedrock::eventstream::{encode_event, encode_exception};
use aai_gateway::*;
use futures::StreamExt;
use serde_json::json;
use server::*;

#[tokio::test]
async fn discovery_lists_on_demand_models_and_all_profile_pages() {
    let (p, s) = stand_in().await;
    let models = p.list_models().await.unwrap();
    let ids: Vec<&str> = models.iter().map(|m| m.model_id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "amazon.nova-lite-v1:0",
            "us.anthropic.claude-x-v1:0",
            "eu.anthropic.claude-x-v1:0"
        ]
    );
    assert!(
        models
            .iter()
            .all(|m| m.context_window.is_none() && m.pricing.is_none())
    );
    assert_eq!(models[1].capabilities.vision, Support::Yes);
    assert!(
        s.auth
            .lock()
            .unwrap()
            .iter()
            .all(|a| a == &format!("Bearer {KEY}"))
    );
}

#[tokio::test]
async fn chat_round_trips_tool_use_and_usage() {
    let (p, s) = stand_in().await;
    let r = p.chat(&ask("us.anthropic.claude-x-v1:0")).await.unwrap();
    assert_eq!(r.model, "us.anthropic.claude-x-v1:0");
    assert_eq!(r.text(), "Checking.");
    assert_eq!(r.stop_reason, StopReason::ToolUse);
    let (id, name, args) = r.tool_calls().next().unwrap();
    assert_eq!(
        (id, name, args["q"].as_str()),
        ("tu_1", "lookup", Some("rust"))
    );
    assert_eq!(
        r.usage,
        Usage {
            input_tokens: Some(20),
            output_tokens: Some(9),
            ..Default::default()
        }
    );

    let seen = s.seen.lock().unwrap();
    let (model, body) = &seen[0];
    assert_eq!(
        model, "us.anthropic.claude-x-v1:0",
        "path segment decodes back to the id"
    );
    assert_eq!(body["system"][0]["text"], "Be brief.");
    assert_eq!(body["inferenceConfig"]["maxTokens"], 256);
    assert_eq!(body["toolConfig"]["tools"][0]["toolSpec"]["name"], "lookup");
    assert_eq!(body["messages"][0]["content"][0]["text"], "ping");
}

#[tokio::test]
async fn stream_decodes_event_stream_frames() {
    let (p, s) = stand_in().await;
    let mut wire = Vec::new();
    for (t, v) in [
        ("messageStart", json!({"role": "assistant"})),
        (
            "contentBlockDelta",
            json!({"contentBlockIndex": 0, "delta": {"text": "Hel"}, "p": "abc"}),
        ),
        (
            "contentBlockDelta",
            json!({"contentBlockIndex": 0, "delta": {"text": "lo"}}),
        ),
        ("contentBlockStop", json!({"contentBlockIndex": 0})),
        (
            "contentBlockStart",
            json!({"contentBlockIndex": 1, "start": {"toolUse": {"toolUseId": "t9", "name": "lookup"}}}),
        ),
        (
            "contentBlockDelta",
            json!({"contentBlockIndex": 1, "delta": {"toolUse": {"input": "{\"q\":\"x\"}"}}}),
        ),
        ("contentBlockStop", json!({"contentBlockIndex": 1})),
        ("messageStop", json!({"stopReason": "tool_use"})),
        (
            "metadata",
            json!({"usage": {"inputTokens": 5, "outputTokens": 3, "totalTokens": 8}, "metrics": {"latencyMs": 1}}),
        ),
    ] {
        wire.extend(encode_event(t, &v));
    }
    *s.stream.lock().unwrap() = wire;

    let events: Vec<_> = p
        .chat_stream(&ask("amazon.nova-lite-v1:0"))
        .await
        .unwrap()
        .collect()
        .await;
    let text: String = events
        .iter()
        .filter_map(|e| match e {
            Ok(StreamEvent::TextDelta { text }) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text, "Hello");
    let Some(Ok(StreamEvent::Completed { response })) = events.last() else {
        panic!("{events:?}")
    };
    assert_eq!(response.text(), "Hello");
    assert_eq!(response.tool_calls().next().unwrap().2["q"], "x");
    assert_eq!(
        response.usage,
        Usage {
            input_tokens: Some(5),
            output_tokens: Some(3),
            ..Default::default()
        }
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Ok(StreamEvent::Completed { .. })))
            .count(),
        1
    );
}

#[tokio::test]
async fn in_stream_exception_is_classified() {
    let (p, s) = stand_in().await;
    let mut wire = encode_event(
        "contentBlockDelta",
        &json!({"contentBlockIndex": 0, "delta": {"text": "a"}}),
    );
    wire.extend(encode_exception(
        "throttlingException",
        "Too many tokens per minute",
    ));
    *s.stream.lock().unwrap() = wire;
    let events: Vec<_> = p.chat_stream(&ask("m")).await.unwrap().collect().await;
    assert_eq!(events.len(), 2);
    assert_eq!(
        events[1].clone().unwrap_err().class(),
        FailureClass::Transient
    );
}

#[tokio::test]
async fn truncated_stream_is_an_error_not_a_silent_success() {
    let (p, s) = stand_in().await;
    let mut wire = encode_event(
        "contentBlockDelta",
        &json!({"contentBlockIndex": 0, "delta": {"text": "a"}}),
    );
    let partial = encode_event("messageStop", &json!({"stopReason": "end_turn"}));
    wire.extend(&partial[..partial.len() - 3]);
    *s.stream.lock().unwrap() = wire;
    let events: Vec<_> = p.chat_stream(&ask("m")).await.unwrap().collect().await;
    assert!(events.last().unwrap().is_err(), "{events:?}");
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Ok(StreamEvent::Completed { .. })))
    );
}
