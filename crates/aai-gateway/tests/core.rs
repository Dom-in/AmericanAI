//! Gateway core behaviour over loopback servers: sampling parameters (GW-22),
//! profile dispatch, errors inside 200s (GW-5), early stream ends (GW-6),
//! connection tests separate from discovery (GW-2/13/27/40) and text-only
//! servers (GW-20). No real provider is contacted and no real key is used.

mod common;

use aai_gateway::*;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use common::*;
use futures::StreamExt;
use serde_json::{Value, json};

// ---- an Anthropic server that rejects sampling parameters -------------------

async fn strict_messages(
    State(s): State<Server>,
    Json(body): Json<Value>,
) -> axum::response::Response {
    s.seen.lock().unwrap().push(body.clone());
    if body.get("temperature").is_some() {
        return (
            StatusCode::BAD_REQUEST,
            r#"{"type":"error","error":{"type":"invalid_request_error","message":"`temperature` is deprecated for this model."}}"#,
        )
            .into_response();
    }
    Json(json!({"model": body["model"], "stop_reason": "end_turn",
        "content": [{"type": "text", "text": "ok"}], "usage": {"input_tokens": 3, "output_tokens": 1}}))
    .into_response()
}

async fn strict_anthropic() -> (String, Server) {
    let s = Server::default();
    let app = Router::new()
        .route("/v1/messages", post(strict_messages))
        .with_state(s.clone());
    (spawn(app).await, s)
}

fn warm(model: &str) -> ChatRequest {
    ChatRequest {
        temperature: Some(0.2),
        ..ask(model)
    }
}

#[tokio::test]
async fn claude_4_7_never_gets_sampling_parameters() {
    let (url, server) = strict_anthropic().await;
    let (gw, _db, _) = gateway().await;
    let acc = gw
        .add_account(account(ProviderKind::Anthropic, &url, Some("sk-ant-test")))
        .await
        .unwrap();
    let resp = gw
        .chat(acc.id, &warm("claude-opus-4-7"), &CallContext::default())
        .await
        .unwrap();
    assert_eq!(resp.text(), "ok");
    let seen = server.seen.lock().unwrap();
    assert_eq!(seen.len(), 1, "omitted up front, no retry needed");
    assert!(seen[0].get("temperature").is_none());
}

#[tokio::test]
async fn a_rejected_sampling_parameter_is_retried_once_without_it() {
    let (url, server) = strict_anthropic().await;
    let (gw, _db, _) = gateway().await;
    let acc = gw
        .add_account(account(ProviderKind::Anthropic, &url, Some("sk-ant-test")))
        .await
        .unwrap();
    // An id whose version cannot be read keeps temperature, then the 400 safety net strips it.
    let events: Vec<_> = gw
        .chat_stream(acc.id, &warm("claude-proxy-alias"), &CallContext::default())
        .await
        .unwrap()
        .collect()
        .await;
    // The fake answers JSON, not SSE: the stream ends without message_stop (GW-6).
    assert!(events.last().unwrap().is_err());
    {
        let seen = server.seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert!(seen[0].get("temperature").is_some());
        assert!(seen[1].get("temperature").is_none());
    }
    let resp = gw
        .chat(acc.id, &warm("claude-proxy-alias"), &CallContext::default())
        .await
        .unwrap();
    assert_eq!(resp.text(), "ok");
}

// ---- OpenAI-compatible edge cases -------------------------------------------

async fn edge_chat(State(s): State<Server>, Json(body): Json<Value>) -> axum::response::Response {
    s.seen.lock().unwrap().push(body.clone());
    match body["model"].as_str().unwrap_or_default() {
        "cut-off" => {
            // Text, then the connection closes with no [DONE] (GW-6).
            let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"Hal\"}}]}\n\n";
            ([("content-type", "text/event-stream")], sse).into_response()
        }
        "error-in-200" => {
            Json(json!({"error": {"code": 402, "message": "Insufficient credits"}})).into_response()
        }
        "flex" => (StatusCode::from_u16(498).unwrap(), "flex tier at capacity").into_response(),
        "pending" => (StatusCode::ACCEPTED, "").into_response(),
        _ => Json(
            json!({"model": body["model"], "choices": [{"finish_reason": "stop",
            "message": {"role": "assistant", "content": "pong"}}],
            "usage": {"prompt_tokens": 2, "completion_tokens": 1}}),
        )
        .into_response(),
    }
}

async fn edge_server() -> (String, Server) {
    let s = Server::default();
    let app = Router::new()
        .route("/v1/models", get(oai_models))
        .route("/v1/chat/completions", post(edge_chat))
        .with_state(s.clone());
    (format!("{}/v1", spawn(app).await), s)
}

#[tokio::test]
async fn a_stream_that_stops_without_done_is_a_failure() {
    let (url, _s) = edge_server().await;
    let (gw, _db, _) = gateway().await;
    let acc = gw
        .add_account(account(ProviderKind::Custom, &url, None))
        .await
        .unwrap();
    let events: Vec<_> = gw
        .chat_stream(acc.id, &ask("cut-off"), &CallContext::default())
        .await
        .unwrap()
        .collect()
        .await;
    assert!(matches!(events[0], Ok(StreamEvent::TextDelta { .. })));
    let Some(Err(e)) = events.last() else {
        panic!("stream must end with an error: {events:?}")
    };
    assert_eq!(e.class(), FailureClass::Transient);
    let sum = gw
        .usage()
        .summary(aai_core::now() - chrono::Duration::hours(1), None)
        .await
        .unwrap();
    assert_eq!((sum.requests, sum.failures), (1, 1));
}

#[tokio::test]
async fn an_error_inside_a_200_is_classified_by_its_code() {
    let (url, _s) = edge_server().await;
    let (gw, _db, _) = gateway().await;
    let acc = gw
        .add_account(account(ProviderKind::Custom, &url, None))
        .await
        .unwrap();
    let err = gw
        .chat(acc.id, &ask("error-in-200"), &CallContext::default())
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            GatewayError::Provider(ProviderError::QuotaExhausted(_))
        ),
        "{err:?}"
    );
}

/// GW-32: "result pending" (HTTP 202) is unsupported, not an empty success.
#[tokio::test]
async fn result_pending_is_unsupported() {
    let (url, _s) = edge_server().await;
    let (gw, _db, _) = gateway().await;
    let acc = gw
        .add_account(account(ProviderKind::NvidiaNim, &url, Some("k")))
        .await
        .unwrap();
    let err = gw
        .chat(acc.id, &ask("pending"), &CallContext::default())
        .await
        .unwrap_err();
    assert!(
        matches!(err, GatewayError::Provider(ProviderError::Unsupported(_))),
        "{err:?}"
    );
}

#[tokio::test]
async fn the_account_profile_classifies_errors() {
    let (url, _s) = edge_server().await;
    let (gw, _db, _) = gateway().await;
    // Groq's profile: 498 "flex tier at capacity" is an outage, not a bad request.
    let groq = gw
        .add_account(account(ProviderKind::Groq, &url, Some("k")))
        .await
        .unwrap();
    let err = gw
        .chat(groq.id, &ask("flex"), &CallContext::default())
        .await
        .unwrap_err();
    let GatewayError::Provider(e) = err else {
        panic!()
    };
    assert_eq!(e.class(), FailureClass::Transient);
    // Without a profile the generic rules call it a bad request.
    let custom = gw
        .add_account(account(ProviderKind::Custom, &url, None))
        .await
        .unwrap();
    let err = gw
        .chat(custom.id, &ask("flex"), &CallContext::default())
        .await
        .unwrap_err();
    let GatewayError::Provider(e) = err else {
        panic!()
    };
    assert_eq!(e.class(), FailureClass::Fatal);
}

#[tokio::test]
async fn discovery_uses_the_profile_price_unit() {
    let (url, _s) = edge_server().await;
    let (gw, _db, _) = gateway().await;
    // Together's price unit is not documented: nothing is stored.
    let together = gw
        .add_account(account(ProviderKind::Together, &url, Some("k")))
        .await
        .unwrap();
    gw.discover_models(together.id).await.unwrap();
    assert!(
        gw.models(Some(together.id))
            .await
            .unwrap()
            .iter()
            .all(|m| m.info.pricing.is_none())
    );
    // SambaNova states USD per token, matching the listed fields.
    let samba = gw
        .add_account(account(ProviderKind::SambaNova, &url, Some("k")))
        .await
        .unwrap();
    gw.discover_models(samba.id).await.unwrap();
    let models = gw.models(Some(samba.id)).await.unwrap();
    let small = models.iter().find(|m| m.info.model_id == "small").unwrap();
    assert!((small.info.pricing.as_ref().unwrap().input_per_mtok - 1.0).abs() < 1e-9);
}

#[tokio::test]
async fn text_only_servers_answer_streams_without_streaming() {
    let (url, server) = edge_server().await;
    let (gw, _db, _) = gateway().await;
    let acc = gw
        .add_account(account(ProviderKind::Gpt4All, &url, None))
        .await
        .unwrap();
    let events: Vec<_> = gw
        .chat_stream(acc.id, &ask("any"), &CallContext::default())
        .await
        .unwrap()
        .collect()
        .await;
    assert!(matches!(
        events.last(),
        Some(Ok(StreamEvent::Completed { .. }))
    ));
    assert!(server.seen.lock().unwrap()[0].get("stream").is_none());
}

// ---- connection tests --------------------------------------------------------

async fn credits(headers: HeaderMap) -> axum::response::Response {
    match headers.get("authorization").and_then(|v| v.to_str().ok()) {
        Some("Bearer good") => Json(json!({"balance": "1.00"})).into_response(),
        _ => (StatusCode::UNAUTHORIZED, "invalid key").into_response(),
    }
}

async fn gateway_server() -> (String, Server) {
    let s = Server::default();
    let app = Router::new()
        // Public, like Vercel's: it proves nothing about the key.
        .route("/v1/models", get(oai_models))
        .route("/v1/credits", get(credits))
        .route("/v1/chat/completions", post(oai_chat))
        .with_state(s.clone());
    (format!("{}/v1", spawn(app).await), s)
}

#[tokio::test]
async fn a_public_model_list_does_not_prove_the_key() {
    let (url, _s) = gateway_server().await;
    let (gw, _db, _) = gateway().await;
    let acc = gw
        .add_account(account(ProviderKind::VercelAiGateway, &url, Some("bad")))
        .await
        .unwrap();
    assert_eq!(gw.discover_models(acc.id).await.unwrap().models_found, 2);
    assert_eq!(
        gw.account(acc.id).await.unwrap().health.status,
        HealthStatus::Unknown
    );

    let err = gw
        .test_connection(acc.id, ConnectionTestOptions::default())
        .await
        .unwrap_err();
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
            api_key: Some("good".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let report = gw
        .test_connection(acc.id, ConnectionTestOptions::default())
        .await
        .unwrap();
    // A key-info read generates no tokens, but no provider documents it as
    // free: the report says "unknown", never "free".
    assert_eq!(report.billing, TestBilling::Unknown);
    assert!(!report.sent_chat_request);
    assert!(matches!(report.method, KeyTest::Get { .. }));
    assert_eq!(
        gw.account(acc.id).await.unwrap().health.status,
        HealthStatus::Healthy
    );
}

#[tokio::test]
async fn a_billed_chat_test_needs_consent_and_is_recorded() {
    let (url, server) = gateway_server().await;
    let (gw, _db, _) = gateway().await;
    let acc = gw
        .add_account(account(ProviderKind::HuggingFace, &url, Some("hf_x")))
        .await
        .unwrap();
    let err = gw
        .test_connection(acc.id, ConnectionTestOptions::default())
        .await
        .unwrap_err();
    assert!(matches!(&err, GatewayError::Invalid(m) if m == PAID_TEST_NEEDS_CONSENT));
    assert!(
        server.seen.lock().unwrap().is_empty(),
        "nothing sent without consent"
    );

    let opts = ConnectionTestOptions {
        allow_paid_chat: true,
        model: Some("small".into()),
    };
    let report = gw.test_connection(acc.id, opts).await.unwrap();
    assert_eq!(report.billing, TestBilling::Billed);
    assert!(report.sent_chat_request && report.method.costs_money());
    assert!(report.billing_note.contains("chat request"));
    assert_eq!(server.seen.lock().unwrap()[0]["max_tokens"], 1);
    let sum = gw
        .usage()
        .summary(aai_core::now() - chrono::Duration::hours(1), None)
        .await
        .unwrap();
    assert_eq!(sum.requests, 1, "the billed test is recorded as usage");
}

#[tokio::test]
async fn fixed_test_urls_are_not_used_on_a_custom_address() {
    let (url, server) = gateway_server().await;
    let (gw, _db, _) = gateway().await;
    // Cohere's key test is a fixed URL on api.cohere.com; on another address it must not run.
    let acc = gw
        .add_account(account(ProviderKind::Cohere, &url, Some("k")))
        .await
        .unwrap();
    let err = gw
        .test_connection(acc.id, ConnectionTestOptions::default())
        .await
        .unwrap_err();
    assert!(matches!(err, GatewayError::Invalid(_)), "{err:?}");
    assert!(server.auth.lock().unwrap().is_empty());
}

#[tokio::test]
async fn kinds_without_a_model_list_say_so_without_penalty() {
    let (url, _s) = gateway_server().await;
    let (gw, _db, _) = gateway().await;
    let acc = gw
        .add_account(account(ProviderKind::Zai, &url, Some("k")))
        .await
        .unwrap();
    let err = gw.discover_models(acc.id).await.unwrap_err();
    assert!(matches!(
        err,
        GatewayError::Provider(ProviderError::Unsupported(_))
    ));
    let a = gw.account(acc.id).await.unwrap();
    assert_eq!(a.health.consecutive_failures, 0);
    // Not-yet-connectable kinds are refused up front.
    assert!(
        gw.add_account(account(
            ProviderKind::Watsonx,
            "https://us-south.ml.cloud.ibm.com/ml/v1",
            Some("k")
        ))
        .await
        .is_err()
    );
}

// ---- thinking levels ---------------------------------------------------------

/// What calls asked for and what was sent, oldest first.
async fn effort_rows(db: &aai_storage::Db) -> Vec<(String, String, Option<String>)> {
    sqlx::query_as("SELECT model_id, asked, used FROM model_call_effort ORDER BY id")
        .fetch_all(db.pool())
        .await
        .unwrap()
}

#[tokio::test]
async fn a_thinking_level_is_mapped_or_dropped_for_the_model_and_recorded() {
    let (url, server) = anthropic_server().await;
    let (gw, db, _) = gateway().await;
    let acc = gw
        .add_account(account(ProviderKind::Anthropic, &url, Some("sk-ant-test")))
        .await
        .unwrap();
    let with = |model: &str, effort| ChatRequest {
        effort,
        ..ask(model)
    };
    let ctx = CallContext::default();

    // Unset: the body has no trace of the setting and nothing is recorded.
    let unset = with("claude-opus-4-5", None);
    assert!(!serde_json::to_string(&unset).unwrap().contains("effort"));
    gw.chat(acc.id, &unset, &ctx).await.unwrap();
    assert!(
        server.seen.lock().unwrap()[0]
            .get("output_config")
            .is_none()
    );
    assert!(effort_rows(&db).await.is_empty());

    for model in ["claude-opus-5-5", "claude-opus-4-5", "claude-haiku-4-5"] {
        gw.chat(acc.id, &with(model, Some(Effort::Max)), &ctx)
            .await
            .unwrap();
    }
    let seen = server.seen.lock().unwrap().clone();
    assert_eq!(seen[1]["output_config"], json!({"effort": "max"}));
    assert_eq!(seen[2]["output_config"], json!({"effort": "high"}));
    assert!(seen[3].get("output_config").is_none());
    let row = |m: &str, used: Option<&str>| (m.into(), "max".into(), used.map(String::from));
    assert_eq!(
        effort_rows(&db).await,
        [
            row("claude-opus-5-5", Some("max")),
            row("claude-opus-4-5", Some("high")),
            row("claude-haiku-4-5", None),
        ]
    );
}

#[tokio::test]
async fn chat_completions_servers_get_their_documented_field_also_when_streaming() {
    let (url, server) = openai_server().await;
    let (gw, _db, _) = gateway().await;
    let mut ids = vec![];
    for kind in [ProviderKind::DeepSeek, ProviderKind::Custom] {
        ids.push(
            gw.add_account(account(kind, &url, Some("sk-test")))
                .await
                .unwrap()
                .id,
        );
    }
    let req = ChatRequest {
        effort: Some(Effort::Xhigh),
        ..ask("deepseek-flash")
    };
    for id in ids {
        let mut s = gw
            .chat_stream(id, &req, &CallContext::default())
            .await
            .unwrap();
        while s.next().await.is_some() {}
    }
    let seen = server.seen.lock().unwrap().clone();
    assert_eq!(seen[0]["reasoning_effort"], "high");
    // An address nobody checked is never sent a level.
    assert!(seen[1].get("reasoning_effort").is_none());
}
