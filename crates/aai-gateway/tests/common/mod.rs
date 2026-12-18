//! Loopback fake provider servers and gateway helpers shared by the
//! integration tests. No real provider is contacted.
#![allow(dead_code)]

use aai_core::EventBus;
use aai_gateway::*;
use aai_storage::Db;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
pub struct Server {
    /// Bodies of chat requests received.
    pub seen: Arc<Mutex<Vec<Value>>>,
    pub auth: Arc<Mutex<Vec<String>>>,
    /// Number of upcoming chat calls that should fail with `fail_status`.
    pub fail_next: Arc<AtomicU32>,
    pub fail_status: Arc<AtomicU32>,
    pub fail_body: Arc<Mutex<String>>,
}

impl Server {
    pub fn fail(&self, times: u32, status: u16, body: &str) {
        self.fail_next.store(times, Ordering::SeqCst);
        self.fail_status.store(status as u32, Ordering::SeqCst);
        *self.fail_body.lock().unwrap() = body.to_string();
    }

    fn take_failure(&self) -> Option<(StatusCode, String)> {
        let n = self.fail_next.load(Ordering::SeqCst);
        if n == 0 {
            return None;
        }
        self.fail_next.store(n - 1, Ordering::SeqCst);
        Some((
            StatusCode::from_u16(self.fail_status.load(Ordering::SeqCst) as u16).unwrap(),
            self.fail_body.lock().unwrap().clone(),
        ))
    }
}

pub async fn spawn(router: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    format!("http://{addr}")
}

// ---- fake OpenAI-compatible server ------------------------------------------

pub async fn oai_models() -> Json<Value> {
    Json(json!({"data": [
        {"id": "small", "context_length": 8192, "pricing": {"prompt": "0.000001", "completion": "0.000002"},
         "supported_parameters": ["tools"], "architecture": {"input_modalities": ["text", "image"]}},
        {"id": "plain"}
    ]}))
}

pub async fn oai_chat(
    State(s): State<Server>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> axum::response::Response {
    s.auth.lock().unwrap().push(
        headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string(),
    );
    s.seen.lock().unwrap().push(body.clone());
    if let Some((status, b)) = s.take_failure() {
        return (status, [("retry-after", "7")], b).into_response();
    }
    if body["stream"] == true {
        let sse = [
            r#"{"model":"small","choices":[{"delta":{"content":"Hello "}}]}"#,
            r#"{"model":"small","choices":[{"delta":{"content":"world"},"finish_reason":"stop"}]}"#,
            r#"{"choices":[],"usage":{"prompt_tokens":11,"completion_tokens":2}}"#,
            "[DONE]",
        ]
        .iter()
        .map(|d| format!("data: {d}\n\n"))
        .collect::<String>();
        return ([("content-type", "text/event-stream")], sse).into_response();
    }
    Json(json!({
        "model": body["model"],
        "choices": [{"finish_reason": "stop", "message": {"role": "assistant", "content": "pong"}}],
        "usage": {"prompt_tokens": 1000, "completion_tokens": 500}
    }))
    .into_response()
}

pub async fn openai_server() -> (String, Server) {
    let s = Server::default();
    let app = Router::new()
        .route("/v1/models", get(oai_models))
        .route("/v1/chat/completions", post(oai_chat))
        .with_state(s.clone());
    (format!("{}/v1", spawn(app).await), s)
}

// ---- fake Anthropic server --------------------------------------------------

pub async fn ant_models(headers: HeaderMap) -> axum::response::Response {
    if headers.get("x-api-key").and_then(|v| v.to_str().ok()) != Some("sk-ant-test") {
        return (StatusCode::UNAUTHORIZED, r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#).into_response();
    }
    Json(json!({"data": [{"id": "claude-test", "display_name": "Claude Test", "max_input_tokens": 200000, "max_tokens": 64000}]})).into_response()
}

pub async fn ant_messages(
    State(s): State<Server>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> axum::response::Response {
    assert_eq!(headers.get("anthropic-version").unwrap(), "2023-06-01");
    s.seen.lock().unwrap().push(body.clone());
    if let Some((status, b)) = s.take_failure() {
        return (status, b).into_response();
    }
    Json(json!({
        "model": "claude-test", "stop_reason": "tool_use",
        "content": [{"type": "text", "text": "Checking."}, {"type": "tool_use", "id": "tu_1", "name": "lookup", "input": {"q": "rust"}}],
        "usage": {"input_tokens": 20, "output_tokens": 9}
    }))
    .into_response()
}

pub async fn anthropic_server() -> (String, Server) {
    let s = Server::default();
    let app = Router::new()
        .route("/v1/models", get(ant_models))
        .route("/v1/messages", post(ant_messages))
        .with_state(s.clone());
    (spawn(app).await, s)
}

// ---- helpers ----------------------------------------------------------------

pub async fn gateway() -> (Gateway, Db, Arc<MemorySecretStore>) {
    let db = Db::open_in_memory().await.unwrap();
    let secrets = Arc::new(MemorySecretStore::default());
    (
        Gateway::new(&db, secrets.clone(), EventBus::default()),
        db,
        secrets,
    )
}

pub fn account(kind: ProviderKind, url: &str, key: Option<&str>) -> NewAccount {
    NewAccount {
        provider: kind,
        display_name: "test".into(),
        base_url: Some(url.into()),
        api_key: key.map(str::to_string),
        account_group: None,
        priority: None,
        monthly_limit_usd: None,
    }
}

pub fn ask(model: &str) -> ChatRequest {
    ChatRequest {
        model: model.into(),
        messages: vec![Message::user("ping")],
        ..Default::default()
    }
}
