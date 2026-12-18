//! `Gateway::list_models` and the connection-test plan, against loopback
//! stand-in servers. No real provider is contacted.

mod common;

use aai_gateway::*;
use axum::Router;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::get;
use common::*;
use serde_json::json;

/// A models endpoint that always answers `status` with `body`.
async fn failing_server(status: u16, body: &'static str) -> String {
    let app = Router::new().route(
        "/v1/models",
        get(move || async move {
            (
                StatusCode::from_u16(status).unwrap(),
                [("retry-after", "9")],
                body,
            )
                .into_response()
        }),
    );
    format!("{}/v1", spawn(app).await)
}

async fn empty_server() -> String {
    let app = Router::new().route(
        "/v1/models",
        get(|| async { axum::Json(json!({"data": []})) }),
    );
    format!("{}/v1", spawn(app).await)
}

#[tokio::test]
async fn lists_exactly_what_the_provider_reports_without_touching_the_registry() {
    let (url, _s) = openai_server().await;
    let (gw, _db, _) = gateway().await;
    let acc = gw
        .add_account(account(ProviderKind::Custom, &url, Some("sk-test")))
        .await
        .unwrap();

    let models = gw.list_models(acc.id).await.unwrap();
    let ids: Vec<_> = models.iter().map(|m| m.model_id.as_str()).collect();
    assert_eq!(ids, ["small", "plain"]);

    let small = &models[0];
    assert_eq!(small.context_window, Some(8192));
    assert_eq!(small.capabilities.tools, Support::Yes);
    assert_eq!(small.capabilities.vision, Support::Yes);
    let p = small.pricing.as_ref().unwrap();
    assert_eq!(p.source, InfoSource::Provider);
    assert!((p.input_per_mtok - 1.0).abs() < 1e-9);

    // Nothing reported: unknown, never guessed.
    let plain = &models[1];
    assert!(plain.pricing.is_none());
    assert_eq!(plain.context_window, None);
    for s in [
        plain.capabilities.tools,
        plain.capabilities.vision,
        plain.capabilities.structured_output,
        plain.capabilities.reasoning,
        plain.capabilities.audio_input,
    ] {
        assert_eq!(s, Support::Unknown);
    }

    assert!(gw.models(Some(acc.id)).await.unwrap().is_empty());
}

#[tokio::test]
async fn an_empty_list_stays_empty() {
    let url = empty_server().await;
    let (gw, _db, _) = gateway().await;
    let acc = gw
        .add_account(account(ProviderKind::Custom, &url, Some("k")))
        .await
        .unwrap();
    assert!(gw.list_models(acc.id).await.unwrap().is_empty());
}

#[tokio::test]
async fn errors_keep_their_class_and_count_against_health() {
    let (gw, _db, _) = gateway().await;
    let cases: [(u16, &'static str, FailureClass); 3] = [
        (
            401,
            r#"{"error":{"message":"bad key"}}"#,
            FailureClass::AccountUnavailable,
        ),
        (
            429,
            r#"{"error":{"message":"slow down"}}"#,
            FailureClass::Transient,
        ),
        (503, "overloaded", FailureClass::Transient),
    ];
    for (status, body, class) in cases {
        let url = failing_server(status, body).await;
        let acc = gw
            .add_account(account(ProviderKind::Custom, &url, Some("k")))
            .await
            .unwrap();
        let err = gw.list_models(acc.id).await.unwrap_err();
        let GatewayError::Provider(e) = &err else {
            panic!("{status}: {err:?}");
        };
        assert_eq!(e.class(), class, "{status}: {e:?}");
        match status {
            401 => assert!(matches!(e, ProviderError::Auth(_)), "{e:?}"),
            429 => assert!(matches!(e, ProviderError::RateLimited { .. }), "{e:?}"),
            // A 503 with Retry-After is read as rate limiting, keeping the hint.
            _ => assert!(
                matches!(e, ProviderError::RateLimited { retry_after: Some(d) } if d.as_secs() == 9),
                "{e:?}"
            ),
        }
        let a = gw.account(acc.id).await.unwrap();
        assert_eq!(a.health.consecutive_failures, 1, "{status}");
    }
}

#[tokio::test]
async fn kinds_without_a_list_are_unsupported() {
    let (url, s) = openai_server().await;
    let (gw, _db, _) = gateway().await;
    let acc = gw
        .add_account(account(ProviderKind::Zai, &url, Some("k")))
        .await
        .unwrap();
    let err = gw.list_models(acc.id).await.unwrap_err();
    assert!(matches!(
        err,
        GatewayError::Provider(ProviderError::Unsupported(_))
    ));
    assert!(s.auth.lock().unwrap().is_empty());
}

#[tokio::test]
async fn local_models_are_priced_as_local_and_the_test_is_not_billed() {
    let (url, _s) = openai_server().await;
    let (gw, _db, _) = gateway().await;
    let acc = gw
        .add_account(account(ProviderKind::LmStudio, &url, None))
        .await
        .unwrap();
    let models = gw.list_models(acc.id).await.unwrap();
    assert_eq!(models.len(), 2);
    for m in &models {
        assert_eq!(m.pricing.as_ref().unwrap().source, InfoSource::Local);
    }
    let plan = gw.connection_test_plan(acc.id).await.unwrap();
    assert_eq!(plan.billing, TestBilling::NotBilled);
    assert!(!plan.sends_chat_request);
}

#[tokio::test]
async fn cloud_test_plans_never_claim_to_be_free() {
    for kind in ProviderKind::ALL {
        let d = kind.descriptor();
        let plan = ConnectionTestPlan::for_provider(&d);
        assert!(!plan.label.to_lowercase().contains("free"), "{kind:?}");
        if d.local {
            continue;
        }
        assert_ne!(plan.billing, TestBilling::NotBilled, "{kind:?}");
        assert_eq!(
            plan.sends_chat_request,
            plan.billing == TestBilling::Billed,
            "{kind:?}"
        );
        if plan.sends_chat_request {
            assert!(plan.billing_note.contains("chat request"), "{kind:?}");
        }
    }
}
