//! The Bedrock stand-in server and request helpers shared by the tests.

use aai_gateway::providers::{BedrockCredentials, BedrockProvider};
use aai_gateway::*;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};
use std::convert::Infallible;
use std::sync::{Arc, Mutex};

pub(crate) const KEY: &str = "ABSKbedrockTestKey0123456789";

#[derive(Clone, Default)]
pub(crate) struct Server {
    /// (model id from the path, request body)
    pub(crate) seen: Arc<Mutex<Vec<(String, Value)>>>,
    pub(crate) auth: Arc<Mutex<Vec<String>>>,
    /// `x-amz-date` header of each request ("" when absent).
    pub(crate) amz_date: Arc<Mutex<Vec<String>>>,
    /// Next response is this error: (status, x-amzn-ErrorType, body).
    pub(crate) fail: Arc<Mutex<Option<(u16, String, String)>>>,
    /// Raw event-stream bytes for converse-stream, sent in small chunks.
    pub(crate) stream: Arc<Mutex<Vec<u8>>>,
}

impl Server {
    pub(crate) fn record(&self, headers: &HeaderMap) -> Option<Response> {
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

pub(crate) fn aws_error(status: u16, t: &str, msg: &str) -> Response {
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

pub(crate) async fn foundation_models(State(s): State<Server>, headers: HeaderMap) -> Response {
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

pub(crate) async fn inference_profiles(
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

pub(crate) async fn converse(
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

pub(crate) async fn converse_stream(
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

pub(crate) async fn stand_in() -> (BedrockProvider, Server) {
    stand_in_with(BedrockCredentials::ApiKey(KEY.into())).await
}

pub(crate) async fn stand_in_with(creds: BedrockCredentials) -> (BedrockProvider, Server) {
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

pub(crate) fn ask(model: &str) -> ChatRequest {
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
