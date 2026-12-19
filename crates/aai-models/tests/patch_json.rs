//! The desktop sends patches as JSON: a missing field means "leave alone",
//! `null` means "clear", a value means "set".

mod common;

use aai_core::id::CompanyId;
use aai_gateway::ProviderKind;
use aai_models::{ManualModel, ManualPatch, ModelKey, Scope, SettingsPatch};
use common::{Env, model};
use serde_json::json;

#[test]
fn settings_patch_distinguishes_absent_null_and_value() {
    let absent: SettingsPatch = serde_json::from_value(json!({})).unwrap();
    assert_eq!(absent.max_tokens_per_request, None);
    assert_eq!(absent.allowed_companies, None);
    let null: SettingsPatch =
        serde_json::from_value(json!({"max_tokens_per_request": null, "allowed_companies": null}))
            .unwrap();
    assert_eq!(null.max_tokens_per_request, Some(None));
    assert_eq!(null.allowed_companies, Some(None));
    let c = CompanyId::new();
    let set: SettingsPatch =
        serde_json::from_value(json!({"max_tokens_per_request": 512, "allowed_companies": [c]}))
            .unwrap();
    assert_eq!(set.max_tokens_per_request, Some(Some(512)));
    assert_eq!(set.allowed_companies, Some(Some(vec![c])));
    // Round trip keeps the three states.
    for p in [absent, null, set] {
        let back: SettingsPatch =
            serde_json::from_value(serde_json::to_value(&p).unwrap()).unwrap();
        assert_eq!(back, p);
    }
    assert!(
        serde_json::from_value::<SettingsPatch>(json!({"max_tokens_per_request": "x"})).is_err()
    );
}

#[test]
fn manual_patch_distinguishes_absent_null_and_value() {
    let p: ManualPatch =
        serde_json::from_value(json!({"context_window": null, "max_output_tokens": 4096})).unwrap();
    assert_eq!(p.context_window, Some(None));
    assert_eq!(p.max_output_tokens, Some(Some(4096)));
    let p: ManualPatch = serde_json::from_value(json!({"display_name": "x"})).unwrap();
    assert_eq!((p.context_window, p.max_output_tokens), (None, None));
    assert_eq!(
        serde_json::to_value(&p).unwrap(),
        json!({"display_name": "x", "capabilities": []})
    );
}

#[tokio::test]
async fn json_patches_clear_and_leave_fields_in_the_store() {
    let env = Env::new().await;
    let acc = env.account(ProviderKind::Perplexity).await;
    let k = ModelKey::new(acc, "sonar");
    env.store
        .add_manual(
            acc,
            &ManualModel {
                model_id: "sonar".into(),
                context_window: Some(100),
                max_output_tokens: Some(50),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let p: ManualPatch = serde_json::from_value(json!({"context_window": null})).unwrap();
    let e = env.store.edit_model(&k, &p).await.unwrap();
    assert_eq!((e.context_window, e.max_output_tokens), (None, Some(50)));

    let set: SettingsPatch = serde_json::from_value(
        json!({"max_tokens_per_request": 100, "allowed_companies": [CompanyId::new()]}),
    )
    .unwrap();
    env.store.update_settings(&k, &set).await.unwrap();
    let favourite_only: SettingsPatch = serde_json::from_value(json!({"favourite": true})).unwrap();
    let e = env
        .store
        .update_settings(&k, &favourite_only)
        .await
        .unwrap();
    assert_eq!(
        e.settings.max_tokens_per_request,
        Some(100),
        "absent leaves it"
    );
    assert!(e.settings.allowed_companies.is_some());
    let clear: SettingsPatch =
        serde_json::from_value(json!({"max_tokens_per_request": null, "allowed_companies": null}))
            .unwrap();
    let e = env.store.update_settings(&k, &clear).await.unwrap();
    assert_eq!(e.settings.max_tokens_per_request, None);
    assert_eq!(e.settings.allowed_companies, None);
    assert!(e.settings.favourite);
}

#[tokio::test]
async fn listing_statuses_show_last_success_and_failures_per_account() {
    let env = Env::new().await;
    assert!(env.store.listing_statuses().await.unwrap().is_empty());
    let ok = env.account(ProviderKind::OpenAi).await;
    let bad = env.account(ProviderKind::Anthropic).await;
    let wide = Scope::provider_wide(ProviderKind::Perplexity);
    env.store
        .apply_listing(ok, &[model("a"), model("b")])
        .await
        .unwrap();
    env.store.apply_listing(bad, &[model("c")]).await.unwrap();
    env.store.apply_listing(wide, &[]).await.unwrap();
    let success_at = env.now();
    env.advance(chrono::Duration::minutes(3));
    env.store
        .record_listing_failure(bad, "connection refused")
        .await
        .unwrap();

    let all = env.store.listing_statuses().await.unwrap();
    assert_eq!(all.len(), 3);
    assert_eq!(all[0].scope, bad, "failing listings first");
    assert!(all[0].status.is_failing());
    assert_eq!(all[0].status.last_success_at, Some(success_at));
    assert_eq!(
        all[0].status.last_error.as_deref(),
        Some("connection refused")
    );
    let okst = all.iter().find(|s| s.scope == ok).unwrap();
    assert!(!okst.status.is_failing());
    assert_eq!(okst.status.last_count, Some(2));
    assert_eq!(okst.status.last_success_at, Some(success_at));
    assert!(all.iter().any(|s| s.scope == wide));
}
