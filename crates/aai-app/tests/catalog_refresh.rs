//! Provider listings feed the model catalogue; connection tests report
//! billing honestly. Only loopback stand-in servers are contacted.

use aai_app::AppCore;
use aai_app::catalog::ScopeOutcome;
use aai_gateway::{ConnectionTestOptions, NewAccount, ProviderKind, TestBilling};
use aai_models::{ModelKey, Scope, SyncOutcome};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const MODELS: &str = r#"{"object":"list","data":[{"id":"alpha-chat"},{"id":"beta-coder"}]}"#;

/// An OpenAI-compatible stand-in: lists two models, or answers HTTP 503
/// while `failing` is set.
async fn serve(failing: Arc<AtomicBool>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let failing = failing.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = sock.read(&mut buf).await;
                let (status, body) = if failing.load(Ordering::SeqCst) {
                    ("503 Service Unavailable", r#"{"error":{"message":"down"}}"#)
                } else {
                    ("200 OK", MODELS)
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.shutdown().await;
            });
        }
    });
    format!("http://{addr}/v1")
}

fn account(provider: ProviderKind, name: &str, base_url: Option<String>) -> NewAccount {
    NewAccount {
        provider,
        display_name: name.into(),
        base_url,
        api_key: None,
        account_group: None,
        priority: None,
        monthly_limit_usd: None,
    }
}

fn ids(outcome: &ScopeOutcome) -> Vec<String> {
    match &outcome.outcome {
        SyncOutcome::Applied(r) => {
            let mut a = r.added.clone();
            a.sort();
            a
        }
        SyncOutcome::ListingFailed { error } => panic!("listing failed: {error}"),
    }
}

#[tokio::test]
async fn refresh_fills_the_catalogue_and_a_failure_keeps_the_last_good_listing() {
    let core = AppCore::open_in_memory().await.unwrap();
    let failing = Arc::new(AtomicBool::new(false));
    let url = serve(failing.clone()).await;
    let a = core
        .gateway
        .add_account(account(ProviderKind::Custom, "Stand-in", Some(url)))
        .await
        .unwrap();
    let scope = Scope::account(a.id, ProviderKind::Custom);

    let first = core.refresh_catalog().await.unwrap();
    assert_eq!(first.outcomes.len(), 1);
    assert_eq!(ids(&first.outcomes[0]), ["alpha-chat", "beta-coder"]);
    let entry = core
        .catalog
        .require(&ModelKey::new(scope, "alpha-chat"))
        .await
        .unwrap();
    assert!(entry.available);

    failing.store(true, Ordering::SeqCst);
    let second = core.refresh_catalog().await.unwrap();
    match &second.outcomes[0].outcome {
        SyncOutcome::ListingFailed { error } => assert!(!error.is_empty()),
        other => panic!("expected a failed listing, got {other:?}"),
    }
    // Nothing was marked gone: a failure is not an empty listing.
    let entry = core
        .catalog
        .require(&ModelKey::new(scope, "beta-coder"))
        .await
        .unwrap();
    assert!(entry.available, "a failed listing must not hide models");
    let status = core.catalog.listing_status(scope).await.unwrap().unwrap();
    assert!(status.is_failing());
    assert_eq!(status.last_count, Some(2));
    assert!(status.last_error.is_some());

    // discover_and_catalog reports the same failure as an error.
    assert!(core.discover_and_catalog(a.id).await.is_err());
    failing.store(false, Ordering::SeqCst);
    let (report, sync) = core.discover_and_catalog(a.id).await.unwrap();
    assert_eq!(report.models_found, 2);
    assert!(sync.added.is_empty(), "already known");
    assert!(
        !core
            .catalog
            .listing_status(scope)
            .await
            .unwrap()
            .unwrap()
            .is_failing()
    );
}

#[tokio::test]
async fn disabled_accounts_are_not_listed_and_manual_models_reach_the_catalogue() {
    let core = AppCore::open_in_memory().await.unwrap();
    let a = core
        .gateway
        .add_account(account(ProviderKind::Mock, "Offline demo", None))
        .await
        .unwrap();
    core.gateway
        .update_account(
            a.id,
            aai_gateway::AccountPatch {
                enabled: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(core.refresh_catalog().await.unwrap().outcomes.is_empty());

    core.add_manual_model(a.id, " my-model ").await.unwrap();
    let key = ModelKey::new(Scope::account(a.id, ProviderKind::Mock), "my-model");
    assert!(core.catalog.require(&key).await.is_ok());
    // Adding it twice is not an error.
    core.add_manual_model(a.id, "my-model").await.unwrap();
}

#[tokio::test]
async fn connection_test_reports_billing_and_never_calls_a_cloud_test_free() {
    let core = AppCore::open_in_memory().await.unwrap();
    let url = serve(Arc::new(AtomicBool::new(false))).await;
    let cloud = core
        .gateway
        .add_account(account(ProviderKind::Custom, "Stand-in", Some(url)))
        .await
        .unwrap();
    let local = core
        .gateway
        .add_account(account(ProviderKind::Mock, "Offline demo", None))
        .await
        .unwrap();

    let plan = core.gateway.connection_test_plan(cloud.id).await.unwrap();
    assert_ne!(plan.billing, TestBilling::NotBilled);
    let report = core
        .gateway
        .test_connection(cloud.id, ConnectionTestOptions::default())
        .await
        .unwrap();
    assert_eq!(report.billing, plan.billing);
    assert!(!report.billing_note.is_empty());

    let plan = core.gateway.connection_test_plan(local.id).await.unwrap();
    assert_eq!(plan.billing, TestBilling::NotBilled);
}
