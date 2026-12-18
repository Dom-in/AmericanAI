//! Provider contract tests.
//!
//! Each test starts a real HTTP server on a loopback port that speaks a
//! provider's wire format, then drives it through the public `Gateway` API.
//! This verifies encoding, decoding, streaming, error classification, usage
//! recording and health tracking over actual sockets, without any paid API.

use aai_core::EventBus;
use aai_gateway::*;
use aai_storage::Db;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use futures::StreamExt;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
struct Server {
    /// Bodies of chat requests received.
    seen: Arc<Mutex<Vec<Value>>>,
    auth: Arc<Mutex<Vec<String>>>,
    /// Number of upcoming chat calls that should fail with `fail_status`.
    fail_next: Arc<AtomicU32>,
    fail_status: Arc<AtomicU32>,
    fail_body: Arc<Mutex<String>>,
}

impl Server {
    fn fail(&self, times: u32, status: u16, body: &str) {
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

async fn spawn(router: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    format!("http://{addr}")
}

// ---- fake OpenAI-compatible server ------------------------------------------

async fn oai_models() -> Json<Value> {
    Json(json!({"data": [
        {"id": "small", "context_length": 8192, "pricing": {"prompt": "0.000001", "completion": "0.000002"},
         "supported_parameters": ["tools"], "architecture": {"input_modalities": ["text", "image"]}},
        {"id": "plain"}
    ]}))
}

async fn oai_chat(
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

async fn openai_server() -> (String, Server) {
    let s = Server::default();
    let app = Router::new()
        .route("/v1/models", get(oai_models))
        .route("/v1/chat/completions", post(oai_chat))
        .with_state(s.clone());
    (format!("{}/v1", spawn(app).await), s)
}

// ---- fake Anthropic server --------------------------------------------------

async fn ant_models(headers: HeaderMap) -> axum::response::Response {
    if headers.get("x-api-key").and_then(|v| v.to_str().ok()) != Some("sk-ant-test") {
        return (StatusCode::UNAUTHORIZED, r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#).into_response();
    }
    Json(json!({"data": [{"id": "claude-test", "display_name": "Claude Test", "max_input_tokens": 200000, "max_tokens": 64000}]})).into_response()
}

async fn ant_messages(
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

async fn anthropic_server() -> (String, Server) {
    let s = Server::default();
    let app = Router::new()
        .route("/v1/models", get(ant_models))
        .route("/v1/messages", post(ant_messages))
        .with_state(s.clone());
    (spawn(app).await, s)
}

// ---- helpers ----------------------------------------------------------------

async fn gateway() -> (Gateway, Db, Arc<MemorySecretStore>) {
    let db = Db::open_in_memory().await.unwrap();
    let secrets = Arc::new(MemorySecretStore::default());
    (
        Gateway::new(&db, secrets.clone(), EventBus::default()),
        db,
        secrets,
    )
}

fn account(kind: ProviderKind, url: &str, key: Option<&str>) -> NewAccount {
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

fn ask(model: &str) -> ChatRequest {
    ChatRequest {
        model: model.into(),
        messages: vec![Message::user("ping")],
        ..Default::default()
    }
}

// ---- tests ------------------------------------------------------------------

#[tokio::test]
async fn openai_compatible_discovery_chat_and_cost() {
    let (url, server) = openai_server().await;
    let (gw, _db, _) = gateway().await;
    let acc = gw
        .add_account(account(ProviderKind::Custom, &url, Some("sk-test")))
        .await
        .unwrap();

    let report = gw.discover_models(acc.id).await.unwrap();
    assert_eq!(report.models_found, 2);
    let models = gw.models(Some(acc.id)).await.unwrap();
    let small = models.iter().find(|m| m.info.model_id == "small").unwrap();
    assert_eq!(small.info.capabilities.vision, Support::Yes);
    let plain = models.iter().find(|m| m.info.model_id == "plain").unwrap();
    assert_eq!(plain.info.capabilities.tools, Support::Unknown);
    assert!(plain.info.pricing.is_none());

    let resp = gw
        .chat(acc.id, &ask("small"), &CallContext::default())
        .await
        .unwrap();
    assert_eq!(resp.text(), "pong");
    assert_eq!(server.auth.lock().unwrap()[0], "Bearer sk-test");

    // 1000 in @ $1/Mtok + 500 out @ $2/Mtok = $0.002, from provider-reported pricing.
    let sum = gw
        .usage()
        .summary(aai_core::now() - chrono::Duration::hours(1), None)
        .await
        .unwrap();
    assert_eq!(sum.requests, 1);
    assert_eq!((sum.input_tokens, sum.output_tokens), (1000, 500));
    assert!((sum.known_cost_usd - 0.002).abs() < 1e-9);
    assert_eq!(
        gw.account(acc.id).await.unwrap().health.status,
        HealthStatus::Healthy
    );

    // A model with no pricing records an unknown cost, never a guess.
    gw.chat(acc.id, &ask("plain"), &CallContext::default())
        .await
        .unwrap();
    let sum = gw
        .usage()
        .summary(aai_core::now() - chrono::Duration::hours(1), None)
        .await
        .unwrap();
    assert_eq!(sum.requests_with_unknown_cost, 1);
    assert!((sum.known_cost_usd - 0.002).abs() < 1e-9);
}

#[tokio::test]
async fn openai_compatible_streaming_records_usage() {
    let (url, _server) = openai_server().await;
    let (gw, _db, _) = gateway().await;
    let acc = gw
        .add_account(account(ProviderKind::Custom, &url, None))
        .await
        .unwrap();
    let events: Vec<_> = gw
        .chat_stream(acc.id, &ask("small"), &CallContext::default())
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
    assert_eq!(text, "Hello world");
    let Some(Ok(StreamEvent::Completed { response })) = events.last() else {
        panic!("stream must end with Completed")
    };
    assert_eq!(response.usage.input_tokens, Some(11));
    let sum = gw
        .usage()
        .summary(aai_core::now() - chrono::Duration::hours(1), None)
        .await
        .unwrap();
    assert_eq!(
        (sum.requests, sum.input_tokens, sum.output_tokens),
        (1, 11, 2)
    );
}

#[tokio::test]
async fn rate_limit_degrades_account_and_sets_cooldown_from_retry_after() {
    let (url, server) = openai_server().await;
    let (gw, _db, _) = gateway().await;
    let acc = gw
        .add_account(account(ProviderKind::Custom, &url, None))
        .await
        .unwrap();
    server.fail(1, 429, "slow down");
    let err = gw
        .chat(acc.id, &ask("small"), &CallContext::default())
        .await
        .unwrap_err();
    let GatewayError::Provider(ProviderError::RateLimited { retry_after }) = err else {
        panic!("expected rate limit, got {err:?}")
    };
    assert_eq!(retry_after.unwrap().as_secs(), 7);

    let a = gw.account(acc.id).await.unwrap();
    assert_eq!(a.health.status, HealthStatus::Degraded);
    assert!(
        !a.is_usable_at(aai_core::now()),
        "account must be in cooldown"
    );
    assert!(
        a.is_usable_at(aai_core::now() + chrono::Duration::seconds(8)),
        "cooldown must lapse after retry-after"
    );

    let sum = gw
        .usage()
        .summary(aai_core::now() - chrono::Duration::hours(1), None)
        .await
        .unwrap();
    assert_eq!((sum.requests, sum.failures), (1, 1));

    // Success clears the cooldown.
    gw.chat(acc.id, &ask("small"), &CallContext::default())
        .await
        .unwrap();
    let a = gw.account(acc.id).await.unwrap();
    assert_eq!(a.health.status, HealthStatus::Healthy);
    assert!(a.health.unavailable_until.is_none());
}

#[tokio::test]
async fn quota_exhaustion_marks_account_unavailable() {
    let (url, server) = openai_server().await;
    let (gw, _db, _) = gateway().await;
    let acc = gw
        .add_account(account(ProviderKind::Custom, &url, None))
        .await
        .unwrap();
    server.fail(
        1,
        429,
        r#"{"error":{"code":"insufficient_quota","message":"You exceeded your current quota"}}"#,
    );
    let err = gw
        .chat(acc.id, &ask("small"), &CallContext::default())
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        GatewayError::Provider(ProviderError::QuotaExhausted(_))
    ));
    let a = gw.account(acc.id).await.unwrap();
    assert_eq!(a.health.status, HealthStatus::Unavailable);
    assert!(!a.is_usable_at(aai_core::now() + chrono::Duration::minutes(30)));
    gw.reset_health(acc.id).await.unwrap();
    assert!(
        gw.account(acc.id)
            .await
            .unwrap()
            .is_usable_at(aai_core::now())
    );
}

#[tokio::test]
async fn bad_request_does_not_penalise_account_health() {
    let (url, server) = openai_server().await;
    let (gw, _db, _) = gateway().await;
    let acc = gw
        .add_account(account(ProviderKind::Custom, &url, None))
        .await
        .unwrap();
    server.fail(1, 400, "unknown parameter");
    assert!(
        gw.chat(acc.id, &ask("small"), &CallContext::default())
            .await
            .is_err()
    );
    let a = gw.account(acc.id).await.unwrap();
    assert_eq!(a.health.consecutive_failures, 0);
    assert!(a.is_usable_at(aai_core::now()));
}

#[tokio::test]
async fn anthropic_discovery_and_tool_use() {
    let (url, server) = anthropic_server().await;
    let (gw, _db, _) = gateway().await;
    let acc = gw
        .add_account(account(ProviderKind::Anthropic, &url, Some("sk-ant-test")))
        .await
        .unwrap();
    assert_eq!(gw.discover_models(acc.id).await.unwrap().models_found, 1);
    let m = &gw.models(Some(acc.id)).await.unwrap()[0];
    assert_eq!(m.info.display_name, "Claude Test");
    assert_eq!(m.info.context_window, Some(200_000));

    let req = ChatRequest {
        model: "claude-test".into(),
        system: Some("be brief".into()),
        messages: vec![Message::user("find rust")],
        tools: vec![ToolSpec {
            name: "lookup".into(),
            description: "search".into(),
            input_schema: json!({"type": "object"}),
        }],
        ..Default::default()
    };
    let resp = gw
        .chat(acc.id, &req, &CallContext::default())
        .await
        .unwrap();
    assert_eq!(resp.stop_reason, StopReason::ToolUse);
    let (id, name, args) = resp.tool_calls().next().unwrap();
    assert_eq!(
        (id, name, args["q"].as_str()),
        ("tu_1", "lookup", Some("rust"))
    );

    let sent = &server.seen.lock().unwrap()[0];
    assert_eq!(sent["system"], "be brief");
    assert_eq!(sent["tools"][0]["name"], "lookup");
    assert!(sent["max_tokens"].as_u64().unwrap() > 0);
}

#[tokio::test]
async fn wrong_key_makes_account_unavailable_and_new_key_recovers() {
    let (url, _server) = anthropic_server().await;
    let (gw, _db, _) = gateway().await;
    let acc = gw
        .add_account(account(ProviderKind::Anthropic, &url, Some("sk-wrong")))
        .await
        .unwrap();
    let err = gw.discover_models(acc.id).await.unwrap_err();
    assert!(
        matches!(err, GatewayError::Provider(ProviderError::Auth(_))),
        "{err:?}"
    );
    assert_eq!(
        gw.account(acc.id).await.unwrap().health.status,
        HealthStatus::Unavailable
    );

    gw.update_account(
        acc.id,
        AccountPatch {
            api_key: Some("sk-ant-test".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(gw.discover_models(acc.id).await.unwrap().models_found, 1);
    assert_eq!(
        gw.account(acc.id).await.unwrap().health.status,
        HealthStatus::Healthy
    );
}

#[tokio::test]
async fn secrets_never_reach_the_database_and_are_removed_with_the_account() {
    let (gw, db, secrets) = gateway().await;
    let acc = gw
        .add_account(account(
            ProviderKind::OpenAi,
            "https://example.invalid/v1",
            Some("sk-very-secret"),
        ))
        .await
        .unwrap();
    assert!(acc.has_secret);
    assert_eq!(
        secrets.get(&acc.secret_ref()).unwrap().as_deref(),
        Some("sk-very-secret")
    );

    let rows: Vec<(String,)> = sqlx::query_as(
        "SELECT COALESCE(base_url,'') || '|' || COALESCE(secret_ref,'') || '|' || health || '|' || display_name FROM provider_accounts",
    )
    .fetch_all(db.pool())
    .await
    .unwrap();
    assert!(
        rows.iter().all(|(r,)| !r.contains("sk-very-secret")),
        "secret leaked into the database"
    );
    assert!(
        !serde_json::to_string(&acc)
            .unwrap()
            .contains("sk-very-secret"),
        "secret leaked into the serialised account"
    );

    gw.remove_account(acc.id).await.unwrap();
    assert_eq!(secrets.get(&acc.secret_ref()).unwrap(), None);
}

#[tokio::test]
async fn account_validation() {
    let (gw, _db, _) = gateway().await;
    assert!(
        gw.add_account(account(ProviderKind::OpenAi, "https://x.test/v1", None))
            .await
            .is_err(),
        "key required"
    );
    assert!(
        gw.add_account(account(ProviderKind::Custom, "not a url", None))
            .await
            .is_err(),
        "url validated"
    );
    let mut a = account(ProviderKind::Ollama, "http://localhost:11434", None);
    a.display_name = "  ".into();
    assert!(gw.add_account(a).await.is_err(), "name required");
}

#[tokio::test]
async fn unreachable_endpoint_is_a_network_error_and_opens_circuit_after_repeats() {
    let (gw, _db, _) = gateway().await;
    // Port 9 (discard) on loopback: connection refused.
    let acc = gw
        .add_account(account(
            ProviderKind::LmStudio,
            "http://127.0.0.1:9/v1",
            None,
        ))
        .await
        .unwrap();
    for i in 1..=3 {
        let err = gw.discover_models(acc.id).await.unwrap_err();
        assert!(
            matches!(
                err,
                GatewayError::Provider(ProviderError::Network(_) | ProviderError::Timeout)
            ),
            "{err:?}"
        );
        let a = gw.account(acc.id).await.unwrap();
        assert_eq!(a.health.consecutive_failures, i);
        if i < 3 {
            assert!(
                a.is_usable_at(aai_core::now()),
                "a single blip must not open the circuit"
            );
        } else {
            assert_eq!(a.health.status, HealthStatus::Unavailable);
            assert!(!a.is_usable_at(aai_core::now()));
        }
    }
}

#[tokio::test]
async fn rediscovery_marks_vanished_models_unavailable_and_keeps_overrides() {
    let (gw, _db, _) = gateway().await;
    let acc = gw
        .add_account(account(ProviderKind::Mock, "", None))
        .await
        .unwrap();
    let mock = MockProvider::new(&["a", "b"]);
    gw.install_provider(acc.id, Arc::new(mock));
    gw.discover_models(acc.id).await.unwrap();
    gw.set_model_overrides(
        acc.id,
        "a",
        &ModelOverrides {
            tier: Some(4),
            context_window: Some(1234),
            ..Default::default()
        },
    )
    .await
    .unwrap();

    gw.install_provider(acc.id, Arc::new(MockProvider::new(&["a"])));
    gw.discover_models(acc.id).await.unwrap();
    let models = gw.models(Some(acc.id)).await.unwrap();
    let a = models.iter().find(|m| m.info.model_id == "a").unwrap();
    let b = models.iter().find(|m| m.info.model_id == "b").unwrap();
    assert!(a.available && !b.available);
    assert_eq!(a.overrides.tier, Some(4));
    assert_eq!(a.info.context_window, Some(1234));
}

#[tokio::test]
async fn account_default_model_must_be_a_known_model_and_can_return_to_auto() {
    let (gw, _db, _) = gateway().await;
    let acc = gw
        .add_account(account(ProviderKind::Mock, "", None))
        .await
        .unwrap();
    assert_eq!(acc.default_model, None, "new accounts start on auto");
    gw.discover_models(acc.id).await.unwrap();

    let unknown = AccountPatch {
        default_model: Some(Some("not-a-model".into())),
        ..Default::default()
    };
    assert!(gw.update_account(acc.id, unknown).await.is_err());

    let pick = AccountPatch {
        default_model: Some(Some("mock-smart".into())),
        ..Default::default()
    };
    assert_eq!(
        gw.update_account(acc.id, pick)
            .await
            .unwrap()
            .default_model
            .as_deref(),
        Some("mock-smart")
    );
    assert_eq!(
        gw.account(acc.id).await.unwrap().default_model.as_deref(),
        Some("mock-smart"),
        "persisted"
    );

    let auto = AccountPatch {
        default_model: Some(None),
        ..Default::default()
    };
    assert_eq!(
        gw.update_account(acc.id, auto).await.unwrap().default_model,
        None
    );
}

#[tokio::test]
async fn a_saved_key_never_follows_the_account_to_another_server() {
    let (gw, _db, secrets) = gateway().await;
    let acc = gw
        .add_account(account(
            ProviderKind::OpenAi,
            "https://api.example.invalid/v1",
            Some("sk-original"),
        ))
        .await
        .unwrap();
    let move_to = |url: Option<&str>, key: Option<&str>| AccountPatch {
        base_url: Some(url.map(str::to_string)),
        api_key: key.map(str::to_string),
        ..Default::default()
    };

    // Another host, another port, another scheme, or back to the default: refused.
    for url in [
        Some("https://attacker.example.invalid/v1"),
        Some("https://api.example.invalid:8443/v1"),
        Some("http://api.example.invalid/v1"),
        None,
    ] {
        let err = gw
            .update_account(acc.id, move_to(url, None))
            .await
            .unwrap_err();
        assert!(
            matches!(&err, GatewayError::Invalid(m) if m == KEY_NEEDED_FOR_NEW_SERVER),
            "{url:?}: {err:?}"
        );
        let now = gw.account(acc.id).await.unwrap();
        assert_eq!(
            now.base_url.as_deref(),
            Some("https://api.example.invalid/v1")
        );
        assert!(now.has_secret);
    }
    // An empty key is no key.
    assert!(
        gw.update_account(
            acc.id,
            move_to(Some("https://attacker.example.invalid"), Some("  "))
        )
        .await
        .is_err()
    );
    assert_eq!(
        secrets.get(&acc.secret_ref()).unwrap().as_deref(),
        Some("sk-original")
    );

    // Another path on the same server keeps the key.
    let same = gw
        .update_account(
            acc.id,
            move_to(Some("https://api.example.invalid/v2"), None),
        )
        .await
        .unwrap();
    assert!(same.has_secret);

    // A new server with its own key in the same change is fine.
    let moved = gw
        .update_account(
            acc.id,
            move_to(Some("https://other.example.invalid/v1"), Some("sk-new")),
        )
        .await
        .unwrap();
    assert_eq!(
        moved.base_url.as_deref(),
        Some("https://other.example.invalid/v1")
    );
    assert_eq!(
        secrets.get(&acc.secret_ref()).unwrap().as_deref(),
        Some("sk-new")
    );
}

#[tokio::test]
async fn an_account_without_a_key_can_move_freely() {
    let (gw, _db, _) = gateway().await;
    let acc = gw
        .add_account(account(
            ProviderKind::Ollama,
            "http://127.0.0.1:11434",
            None,
        ))
        .await
        .unwrap();
    let moved = gw
        .update_account(
            acc.id,
            AccountPatch {
                base_url: Some(Some("http://192.168.1.20:11434".into())),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(moved.base_url.as_deref(), Some("http://192.168.1.20:11434"));
}
