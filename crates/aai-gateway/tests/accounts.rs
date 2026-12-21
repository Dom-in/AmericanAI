//! Account lifecycle tests: secrets, validation, health and the registry.

mod common;

use aai_core::id::AccountId;
use aai_gateway::*;
use common::*;
use std::sync::Arc;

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

/// GW-15: a local server that is switched off makes the account unavailable
/// at once (no retry storm); the port is re-checked before the next request,
/// and the account works again as soon as the server is back.
#[tokio::test]
async fn switched_off_local_server_is_unavailable_and_rechecked() {
    let (gw, _db, _) = gateway().await;
    // Reserve a free loopback port, then close it: connections are refused.
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let acc = gw
        .add_account(account(
            ProviderKind::LmStudio,
            &format!("http://127.0.0.1:{port}/v1"),
            None,
        ))
        .await
        .unwrap();
    let err = gw.discover_models(acc.id).await.unwrap_err();
    let GatewayError::Provider(e) = &err else {
        panic!("{err:?}")
    };
    assert!(e.is_local_server_down(), "{e:?}");
    assert_eq!(e.class(), FailureClass::AccountUnavailable);
    let a = gw.account(acc.id).await.unwrap();
    assert_eq!(a.health.status, HealthStatus::Unavailable);
    assert!(!a.is_usable_at(aai_core::now()));
    assert!(a.is_usable_at(aai_core::now() + chrono::Duration::seconds(31)));

    // Still off: the re-check refuses before any request is sent.
    let err = gw
        .chat(acc.id, &ask("small"), &CallContext::default())
        .await
        .unwrap_err();
    assert!(matches!(&err, GatewayError::Provider(e) if e.is_local_server_down()));
    assert_eq!(
        gw.account(acc.id)
            .await
            .unwrap()
            .health
            .consecutive_failures,
        2
    );

    // The server comes back on the same port: the re-check passes.
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .unwrap();
    let s = Server::default();
    let app = axum::Router::new()
        .route("/v1/chat/completions", axum::routing::post(oai_chat))
        .with_state(s.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let resp = gw
        .chat(acc.id, &ask("small"), &CallContext::default())
        .await
        .unwrap();
    assert_eq!(resp.text(), "pong");
    assert_eq!(
        gw.account(acc.id).await.unwrap().health.status,
        HealthStatus::Healthy
    );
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

struct Device(MockProvider);

#[async_trait::async_trait]
impl PairedDevices for Device {
    async fn list_models(&self, _: AccountId) -> Result<Vec<ModelInfo>, ProviderError> {
        self.0.list_models().await
    }
    async fn chat(&self, _: AccountId, req: &ChatRequest) -> Result<ChatResponse, ProviderError> {
        self.0.chat(req).await
    }
}

#[tokio::test]
async fn the_account_of_a_paired_computer_comes_and_goes_with_the_pairing() {
    let (gw, _db, _) = gateway().await;
    let by_hand = account(ProviderKind::PairedDevice, "http://192.168.1.2", None);
    assert!(gw.add_account(by_hand).await.is_err());
    let id = AccountId::new();
    let acc = gw.put_device_account(id, "gpu-box", false).await.unwrap();
    assert!(acc.enabled && !acc.has_secret && acc.base_url.is_none());

    // Nothing reaches the computer yet: said as it is, and another account helps.
    let offline = gw.discover_models(id).await.unwrap_err();
    assert!(offline.to_string().contains("not available"), "{offline}");
    gw.set_paired_devices(Arc::new(Device(MockProvider::new(&["llama"]))));
    gw.discover_models(id).await.unwrap();
    assert_eq!(gw.models(Some(id)).await.unwrap().len(), 1);

    // It gets no key or address, and is not removed like other accounts.
    for patch in [
        AccountPatch {
            api_key: Some("sk-x".into()),
            ..Default::default()
        },
        AccountPatch {
            base_url: Some(Some("http://127.0.0.1:1".into())),
            ..Default::default()
        },
    ] {
        assert!(gw.update_account(id, patch).await.is_err());
    }
    assert!(gw.remove_account(id).await.is_err());

    // Switched off with the connection; the owner's own accounts are safe from this.
    gw.drop_device_account(id, false).await.unwrap();
    assert!(!gw.account(id).await.unwrap().enabled);
    let kept = gw.put_device_account(id, "gpu-box", false).await.unwrap();
    assert!(!kept.enabled, "switched on only when asked");
    let own = gw
        .add_account(account(ProviderKind::Mock, "", None))
        .await
        .unwrap();
    assert!(gw.drop_device_account(own.id, true).await.is_err());
    gw.drop_device_account(id, true).await.unwrap();
    assert!(gw.account(id).await.is_err());
}
