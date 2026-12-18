//! Bedrock adapter contract tests against a loopback stand-in server that
//! speaks the Converse JSON API, AWS event-stream framing and AWS error
//! shapes. Never calls AWS.

use aai_gateway::providers::bedrock::eventstream::{encode_event, encode_exception};
use aai_gateway::providers::{BedrockCredentials, BedrockProvider};
use aai_gateway::*;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures::StreamExt;
use serde_json::{Value, json};
use std::convert::Infallible;
use std::sync::{Arc, Mutex};

const KEY: &str = "ABSKbedrockTestKey0123456789";

#[derive(Clone, Default)]
struct Server {
    /// (model id from the path, request body)
    seen: Arc<Mutex<Vec<(String, Value)>>>,
    auth: Arc<Mutex<Vec<String>>>,
    /// `x-amz-date` header of each request ("" when absent).
    amz_date: Arc<Mutex<Vec<String>>>,
    /// Next response is this error: (status, x-amzn-ErrorType, body).
    fail: Arc<Mutex<Option<(u16, String, String)>>>,
    /// Raw event-stream bytes for converse-stream, sent in small chunks.
    stream: Arc<Mutex<Vec<u8>>>,
}

impl Server {
    fn record(&self, headers: &HeaderMap) -> Option<Response> {
        let auth = headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string();
        self.auth.lock().unwrap().push(auth.clone());
        let date = headers
            .get("x-amz-date")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string();
        self.amz_date.lock().unwrap().push(date);
        if auth != format!("Bearer {KEY}") {
            return Some(aws_error(
                403,
                "UnrecognizedClientException",
                "The security token included in the request is invalid.",
            ));
        }
        let (status, t, body) = self.fail.lock().unwrap().take()?;
        let mut r = (StatusCode::from_u16(status).unwrap(), body).into_response();
        r.headers_mut()
            .insert("x-amzn-ErrorType", t.parse().unwrap());
        if status == 429 {
            r.headers_mut().insert("retry-after", "7".parse().unwrap());
        }
        Some(r)
    }
}

fn aws_error(status: u16, t: &str, msg: &str) -> Response {
    let mut r = (
        StatusCode::from_u16(status).unwrap(),
        json!({ "message": msg }).to_string(),
    )
        .into_response();
    r.headers_mut().insert(
        "x-amzn-ErrorType",
        format!("{t}:http://internal.amazon.com/coral/com.amazon.bedrock/")
            .parse()
            .unwrap(),
    );
    r
}

async fn foundation_models(State(s): State<Server>, headers: HeaderMap) -> Response {
    if let Some(r) = s.record(&headers) {
        return r;
    }
    Json(json!({"modelSummaries": [
        {"modelId": "amazon.nova-lite-v1:0", "modelName": "Nova Lite", "providerName": "Amazon",
         "inputModalities": ["TEXT", "IMAGE"], "outputModalities": ["TEXT"],
         "responseStreamingSupported": true, "inferenceTypesSupported": ["ON_DEMAND"]},
        {"modelId": "anthropic.claude-x-v1:0", "modelName": "Claude X", "providerName": "Anthropic",
         "inputModalities": ["TEXT", "IMAGE"], "outputModalities": ["TEXT"],
         "responseStreamingSupported": true, "inferenceTypesSupported": ["INFERENCE_PROFILE"]}
    ]}))
    .into_response()
}

async fn inference_profiles(
    State(s): State<Server>,
    headers: HeaderMap,
    axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Response {
    if let Some(r) = s.record(&headers) {
        return r;
    }
    // Two pages, to exercise nextToken.
    match q.get("nextToken").map(String::as_str) {
        None => Json(json!({"nextToken": "p2", "inferenceProfileSummaries": [
            {"inferenceProfileId": "us.anthropic.claude-x-v1:0", "inferenceProfileName": "US Claude X", "status": "ACTIVE",
             "models": [{"modelArn": "arn:aws:bedrock:us-east-1::foundation-model/anthropic.claude-x-v1:0"}]}
        ]})),
        Some(_) => Json(json!({"inferenceProfileSummaries": [
            {"inferenceProfileId": "eu.anthropic.claude-x-v1:0", "inferenceProfileName": "EU Claude X", "status": "ACTIVE",
             "models": [{"modelArn": "arn:aws:bedrock:eu-west-1::foundation-model/anthropic.claude-x-v1:0"}]}
        ]})),
    }
    .into_response()
}

async fn converse(
    State(s): State<Server>,
    Path(model): Path<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    s.seen.lock().unwrap().push((model, body));
    if let Some(r) = s.record(&headers) {
        return r;
    }
    Json(json!({
        "output": {"message": {"role": "assistant", "content": [
            {"text": "Checking."},
            {"toolUse": {"toolUseId": "tu_1", "name": "lookup", "input": {"q": "rust"}}}
        ]}},
        "stopReason": "tool_use",
        "usage": {"inputTokens": 20, "outputTokens": 9, "totalTokens": 29},
        "metrics": {"latencyMs": 12}
    }))
    .into_response()
}

async fn converse_stream(
    State(s): State<Server>,
    Path(model): Path<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    s.seen.lock().unwrap().push((model, body));
    if let Some(r) = s.record(&headers) {
        return r;
    }
    let wire = s.stream.lock().unwrap().clone();
    let chunks: Vec<Result<Vec<u8>, Infallible>> = wire.chunks(7).map(|c| Ok(c.to_vec())).collect();
    Response::builder()
        .header("content-type", "application/vnd.amazon.eventstream")
        .body(Body::from_stream(futures::stream::iter(chunks)))
        .unwrap()
}

async fn stand_in() -> (BedrockProvider, Server) {
    stand_in_with(BedrockCredentials::ApiKey(KEY.into())).await
}

async fn stand_in_with(creds: BedrockCredentials) -> (BedrockProvider, Server) {
    let s = Server::default();
    let app = Router::new()
        .route("/foundation-models", get(foundation_models))
        .route("/inference-profiles", get(inference_profiles))
        .route("/model/{model}/converse", post(converse))
        .route("/model/{model}/converse-stream", post(converse_stream))
        .with_state(s.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let base = format!("http://{addr}");
    let p =
        BedrockProvider::with_endpoints(reqwest::Client::new(), "us-east-1", &base, &base, creds);
    (p, s)
}

fn ask(model: &str) -> ChatRequest {
    ChatRequest {
        model: model.into(),
        system: Some("Be brief.".into()),
        messages: vec![Message::user("ping")],
        tools: vec![ToolSpec {
            name: "lookup".into(),
            description: "Look something up".into(),
            input_schema: json!({"type": "object", "properties": {"q": {"type": "string"}}}),
        }],
        max_tokens: Some(256),
        ..Default::default()
    }
}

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
            output_tokens: Some(9)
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
            output_tokens: Some(3)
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

#[tokio::test]
async fn aws_errors_map_to_the_right_failure_class() {
    let (p, s) = stand_in().await;
    let cases: &[(u16, &str, &str, &str)] = &[
        (
            429,
            "ThrottlingException",
            "Too many requests",
            "rate_limited",
        ),
        (
            429,
            "ModelNotReadyException",
            "Model is loading",
            "rate_limited",
        ),
        (
            400,
            "ServiceQuotaExceededException",
            "exceeds the service quota",
            "quota_exhausted",
        ),
        (
            403,
            "AccessDeniedException",
            "You don't have access to the model",
            "auth",
        ),
        (
            404,
            "ResourceNotFoundException",
            "Could not resolve the foundation model",
            "model_not_found",
        ),
        (
            400,
            "ValidationException",
            "Input is too long for requested model.",
            "context_too_long",
        ),
        (
            400,
            "ValidationException",
            "Malformed input request",
            "invalid_request",
        ),
        (
            503,
            "ServiceUnavailableException",
            "Too many connections",
            "server",
        ),
        (408, "ModelTimeoutException", "timed out", "timeout"),
        (
            404,
            "ResourceNotFoundException",
            "Model use case details have not been submitted for this account.",
            "auth",
        ),
    ];
    for (status, t, msg, kind) in cases {
        *s.fail.lock().unwrap() =
            Some((*status, t.to_string(), json!({"message": msg}).to_string()));
        let e = p.chat(&ask("m")).await.unwrap_err();
        assert_eq!(e.kind(), *kind, "{t} {msg}: {e:?}");
        if *t == "ThrottlingException" {
            assert_eq!(e.retry_after(), Some(std::time::Duration::from_secs(7)));
        }
        if msg.contains("use case") {
            assert_eq!(e.class(), FailureClass::AccountUnavailable);
            assert!(e.to_string().contains("use-case form"), "{e}");
        }
    }
    // The same mapping applies before a stream starts.
    *s.fail.lock().unwrap() = Some((429, "ThrottlingException".into(), "{}".into()));
    assert_eq!(
        p.chat_stream(&ask("m")).await.err().unwrap().kind(),
        "rate_limited"
    );
}

#[tokio::test]
async fn wrong_key_is_an_auth_failure_and_never_echoed() {
    let (p, s) = stand_in_with(BedrockCredentials::ApiKey("ABSKwrongKeyValue000".into())).await;
    let e = p.list_models().await.unwrap_err();
    assert_eq!(e.class(), FailureClass::AccountUnavailable);
    assert!(!e.to_string().contains("ABSKwrongKeyValue000"));

    // A server that echoes the key back in its message gets it redacted.
    let (p, s2) = stand_in().await;
    *s2.fail.lock().unwrap() = Some((
        403,
        "AccessDeniedException".into(),
        json!({"message": format!("key {KEY} denied")}).to_string(),
    ));
    let e = p.chat(&ask("m")).await.unwrap_err();
    assert!(
        !e.to_string().contains(KEY) && e.to_string().contains("[redacted]"),
        "{e}"
    );
    drop(s);
}

#[tokio::test]
async fn sigv4_signs_and_empty_key_fails_without_any_request() {
    // A SigV4 account sends a signed request. The stand-in only accepts the
    // test API key, so the signed request is refused as an auth failure.
    let (p, s) = stand_in_with(BedrockCredentials::SigV4 {
        access_key_id: "AKIDEXAMPLE".into(),
        secret_access_key: "secret".into(),
        session_token: None,
    })
    .await;
    assert_eq!(p.chat(&ask("m")).await.unwrap_err().kind(), "auth");
    let auth = s.auth.lock().unwrap().clone();
    assert_eq!(auth.len(), 1);
    assert!(
        auth[0].starts_with("AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/"),
        "{}",
        auth[0]
    );
    assert!(!auth[0].contains("secret"));
    let date = s.amz_date.lock().unwrap().clone();
    assert_eq!(date.len(), 1);
    assert_eq!(date[0].len(), 16, "x-amz-date like 20261218T120000Z");
    assert!(date[0].ends_with('Z'));

    let (p2, s2) = stand_in_with(BedrockCredentials::ApiKey("  ".into())).await;
    assert_eq!(
        p2.list_models().await.unwrap_err().kind(),
        "missing_credential"
    );
    assert!(s2.auth.lock().unwrap().is_empty());
}
