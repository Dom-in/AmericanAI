mod common;

use aai_core::id::{AccountId, CompanyId};
use aai_gateway::{ProviderKind, Support};
use aai_models::{
    AccessTier, Capability, CatalogHints, ManualModel, ManualPatch, ModelKey, PriceInput, Scope,
    SettingsPatch, Source, TierInput,
};
use common::{Env, model, priced};

#[tokio::test]
async fn account_entry_wins_and_provider_wide_entry_fills_gaps() {
    let env = Env::new().await;
    let acc = env.account(ProviderKind::Perplexity).await;
    let wide = Scope::provider_wide(ProviderKind::Perplexity);
    let s = &env.store;
    s.add_manual(
        acc,
        &ManualModel {
            model_id: "sonar".into(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    s.add_manual(
        wide,
        &ManualModel {
            model_id: "sonar".into(),
            context_window: Some(127_000),
            capabilities: vec![
                (Capability::Streaming, Support::Yes),
                (Capability::Tools, Support::No),
            ],
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let wk = ModelKey::new(wide, "sonar");
    s.set_price(
        &wk,
        Some(&PriceInput {
            input_per_mtok: 1.0,
            output_per_mtok: 1.0,
            cached_input_per_mtok: None,
            currency: "USD".into(),
            source_url: Some("https://docs.perplexity.ai/guides/pricing".into()),
            as_of: None,
        }),
    )
    .await
    .unwrap();
    s.set_access_tier(
        &wk,
        &TierInput {
            tier: AccessTier::Paid,
            limit_text: None,
            source_url: None,
            as_of: None,
        },
    )
    .await
    .unwrap();
    // The account's own value for tools wins over the provider-wide "no".
    s.edit_model(
        &ModelKey::new(acc, "sonar"),
        &ManualPatch {
            capabilities: vec![(Capability::Tools, Support::Yes)],
            ..Default::default()
        },
    )
    .await
    .unwrap();

    let snap = s.hints_snapshot().await.unwrap();
    assert_eq!(snap.len(), 2);
    let (p, a) = (ProviderKind::Perplexity, acc.account_id());
    let h = snap.hints(p, a, "sonar").unwrap();
    assert_eq!(h.account_id, a);
    assert_eq!(h.context_window, Some(127_000));
    assert_eq!(snap.pricing(p, a, "sonar").unwrap().input_per_mtok, 1.0);
    assert_eq!(snap.access_tier(p, a, "sonar").tier, AccessTier::Paid);
    assert_eq!(
        snap.capability(p, a, "sonar", Capability::Tools).support,
        Support::Yes
    );
    let st = snap.capability(p, a, "sonar", Capability::Streaming);
    assert_eq!((st.support, st.source), (Support::Yes, Source::Manual));

    // Another account of the same provider sees the provider-wide entry.
    let other = Some(AccountId::new());
    assert_eq!(
        snap.capability(p, other, "sonar", Capability::Tools)
            .support,
        Support::No
    );
    assert_eq!(snap.hints(p, None, "sonar").unwrap().account_id, None);

    // A disabled provider-wide entry disables it everywhere.
    s.update_settings(
        &wk,
        &SettingsPatch {
            enabled: Some(false),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let snap = s.hints_snapshot().await.unwrap();
    assert!(!snap.settings(p, a, "sonar").enabled);
}

#[tokio::test]
async fn unknown_models_get_unknown_hints_never_free() {
    let env = Env::new().await;
    let acc = env.account(ProviderKind::OpenAi).await;
    env.store
        .apply_listing(acc, &[model("gpt-x"), priced("gpt-y", 0.0, 0.0)])
        .await
        .unwrap();
    let snap = env.store.hints_snapshot().await.unwrap();
    let (p, a) = (ProviderKind::OpenAi, acc.account_id());
    assert!(snap.hints(p, a, "missing").is_none());
    assert!(snap.pricing(p, a, "missing").is_none());
    assert_eq!(snap.access_tier(p, a, "missing").tier, AccessTier::Unknown);
    assert_eq!(
        snap.capability(p, a, "missing", Capability::Tools).support,
        Support::Unknown
    );
    assert!(snap.settings(p, a, "missing").enabled);
    assert!(snap.pricing(p, a, "gpt-x").is_none());
    // A provider-reported zero price is a price, but the tier stays unknown.
    assert_eq!(snap.pricing(p, a, "gpt-y").unwrap().input_per_mtok, 0.0);
    assert_eq!(snap.access_tier(p, a, "gpt-y").tier, AccessTier::Unknown);
}

#[tokio::test]
async fn settings_restrictions_are_visible_to_the_router() {
    let env = Env::new().await;
    let acc = env.account(ProviderKind::Anthropic).await;
    env.store
        .apply_listing(acc, &[model("claude-x")])
        .await
        .unwrap();
    let company = CompanyId::new();
    env.store
        .update_settings(
            &ModelKey::new(acc, "claude-x"),
            &SettingsPatch {
                max_tokens_per_request: Some(Some(1000)),
                allowed_companies: Some(Some(vec![company])),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let snap = env.store.hints_snapshot().await.unwrap();
    let st = snap.settings(ProviderKind::Anthropic, acc.account_id(), "claude-x");
    assert_eq!(st.max_tokens_per_request, Some(1000));
    assert!(st.allows_company(company) && !st.allows_company(CompanyId::new()));
}

/// The router can hold the hints behind the trait object.
#[test]
fn the_trait_is_object_safe() {
    let snap: Box<dyn CatalogHints> = Box::new(aai_models::HintsSnapshot::default());
    assert!(snap.hints(ProviderKind::Mock, None, "x").is_none());
}
