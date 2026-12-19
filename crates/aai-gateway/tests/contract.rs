//! Provider contract tests.
//!
//! Each test starts a real HTTP server on a loopback port that speaks a
//! provider's wire format, then drives it through the public `Gateway` API.
//! This verifies encoding, decoding, streaming, error classification, usage
//! recording and health tracking over actual sockets, without any paid API.

mod common;

use aai_gateway::*;
use common::*;
use futures::StreamExt;
use serde_json::json;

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
