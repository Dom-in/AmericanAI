mod common;

use aai_core::id::CompanyId;
use aai_gateway::{ProviderKind, Support};
use aai_models::{
    AccessTier, Capability, CatalogError, ManualModel, ManualPatch, ModelKey, Origin, PriceInput,
    Scope, SettingsPatch, Source, TierInput,
};
use common::{Env, model, rich};

fn perplexity_model(id: &str) -> ManualModel {
    ManualModel {
        model_id: id.into(),
        display_name: Some("Sonar Pro".into()),
        context_window: Some(200_000),
        max_output_tokens: Some(8_000),
        capabilities: vec![(Capability::Streaming, Support::Yes)],
    }
}

#[tokio::test]
async fn add_edit_and_remove_a_manual_model() {
    let env = Env::new().await;
    let acc = env.account(ProviderKind::Perplexity).await;
    let e = env
        .store
        .add_manual(acc, &perplexity_model(" sonar-pro "))
        .await
        .unwrap();
    assert_eq!(e.model_id, "sonar-pro");
    assert_eq!(e.origin, Origin::Manual);
    assert!(e.details_manual && e.available);
    assert_eq!(e.family, "other");
    let s = e.capabilities.get(Capability::Streaming);
    assert_eq!((s.support, s.source), (Support::Yes, Source::Manual));
    assert_eq!(e.capabilities.support(Capability::Tools), Support::Unknown);
    assert_eq!(e.access.tier, AccessTier::Unknown);
    assert!(e.pricing.is_none());

    let dup = env
        .store
        .add_manual(acc, &perplexity_model("sonar-pro"))
        .await;
    assert!(matches!(dup, Err(CatalogError::Duplicate { .. })));

    let k = ModelKey::new(acc, "sonar-pro");
    let e = env
        .store
        .edit_model(
            &k,
            &ManualPatch {
                display_name: Some("Sonar Pro (edited)".into()),
                max_output_tokens: Some(None),
                capabilities: vec![(Capability::Tools, Support::No)],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(e.display_name, "Sonar Pro (edited)");
    assert_eq!(e.max_output_tokens, None);
    assert_eq!(e.context_window, Some(200_000));
    assert_eq!(e.capabilities.get(Capability::Tools).source, Source::Manual);

    env.store
        .reset_capability(&k, Capability::Tools)
        .await
        .unwrap();
    let e = env.store.require(&k).await.unwrap();
    assert_eq!(e.capabilities.support(Capability::Tools), Support::Unknown);

    env.store.remove_manual(&k).await.unwrap();
    assert!(env.store.get(&k).await.unwrap().is_none());
    assert!(matches!(
        env.store.remove_manual(&k).await,
        Err(CatalogError::NotFound { .. })
    ));
}

#[tokio::test]
async fn discovered_models_cannot_be_removed_and_manual_input_is_validated() {
    let env = Env::new().await;
    let acc = env.account(ProviderKind::OpenAi).await;
    env.store
        .apply_listing(acc, &[model("gpt-x")])
        .await
        .unwrap();
    let r = env.store.remove_manual(&ModelKey::new(acc, "gpt-x")).await;
    assert!(matches!(r, Err(CatalogError::NotManual { .. })));

    for bad in [
        ManualModel {
            model_id: "  ".into(),
            ..Default::default()
        },
        ManualModel {
            model_id: "m".into(),
            context_window: Some(0),
            ..Default::default()
        },
        ManualModel {
            model_id: "m".into(),
            display_name: Some("x".repeat(5000)),
            ..Default::default()
        },
    ] {
        assert!(matches!(
            env.store.add_manual(acc, &bad).await,
            Err(CatalogError::Invalid(_))
        ));
    }
    let k = ModelKey::new(acc, "gpt-x");
    let empty_name = ManualPatch {
        display_name: Some("  ".into()),
        ..Default::default()
    };
    assert!(env.store.edit_model(&k, &empty_name).await.is_err());
    let missing = ModelKey::new(acc, "nope");
    assert!(matches!(
        env.store
            .edit_model(&missing, &ManualPatch::default())
            .await,
        Err(CatalogError::NotFound { .. })
    ));
}

#[tokio::test]
async fn manual_entries_are_not_marked_gone_and_a_listing_adopts_them() {
    let env = Env::new().await;
    let acc = env.account(ProviderKind::Cohere).await;
    env.store
        .add_manual(
            acc,
            &ManualModel {
                model_id: "command-r".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let r = env
        .store
        .apply_listing(acc, &[model("other")])
        .await
        .unwrap();
    assert!(r.marked_unavailable.is_empty());
    let k = ModelKey::new(acc, "command-r");
    assert!(env.store.require(&k).await.unwrap().available);

    // Now the provider lists it: it becomes discovered, capabilities fill in.
    env.store
        .apply_listing(acc, &[rich("command-r", 128_000)])
        .await
        .unwrap();
    let e = env.store.require(&k).await.unwrap();
    assert_eq!(e.origin, Origin::Discovered);
    assert_eq!(e.family, "command");
    assert_eq!(e.capabilities.support(Capability::Tools), Support::Yes);
    // Details stay pinned to what the owner registered (the id as name).
    assert_eq!(e.display_name, "command-r");
}

#[tokio::test]
async fn provider_wide_and_local_manual_entries() {
    let env = Env::new().await;
    let wide = Scope::provider_wide(ProviderKind::Perplexity);
    let e = env
        .store
        .add_manual(wide, &perplexity_model("sonar"))
        .await
        .unwrap();
    assert_eq!(e.account_id, None);
    assert_eq!(e.scope(), wide);

    let local = env.account(ProviderKind::LmStudio).await;
    let e = env
        .store
        .add_manual(
            local,
            &ManualModel {
                model_id: "qwen2.5-7b-instruct".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(e.local);
    assert_eq!(e.access.tier, AccessTier::Local);
    assert_eq!(e.pricing.unwrap().source, Source::Local);
}

#[tokio::test]
async fn owner_settings_round_trip_and_validate() {
    let env = Env::new().await;
    let acc = env.account(ProviderKind::OpenAi).await;
    env.store
        .apply_listing(acc, &[model("gpt-x")])
        .await
        .unwrap();
    let k = ModelKey::new(acc, "gpt-x");
    let (c1, c2) = (CompanyId::new(), CompanyId::new());
    let e = env
        .store
        .update_settings(
            &k,
            &SettingsPatch {
                enabled: Some(false),
                favourite: Some(true),
                max_tokens_per_request: Some(Some(4096)),
                allowed_companies: Some(Some(vec![c1, c1])),
                priority: Some(-3),
            },
        )
        .await
        .unwrap();
    let s = &e.settings;
    assert!(!s.enabled && s.favourite);
    assert_eq!(s.max_tokens_per_request, Some(4096));
    assert_eq!(s.allowed_companies, Some(vec![c1]));
    assert!(s.allows_company(c1) && !s.allows_company(c2));
    assert_eq!(s.priority, -3);

    // Partial patch leaves the rest alone; Some(None) clears.
    let e = env
        .store
        .update_settings(
            &k,
            &SettingsPatch {
                allowed_companies: Some(None),
                max_tokens_per_request: Some(None),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(e.settings.favourite && !e.settings.enabled);
    assert!(e.settings.allowed_companies.is_none() && e.settings.max_tokens_per_request.is_none());
    assert!(e.settings.allows_company(c2));

    for bad in [
        SettingsPatch {
            max_tokens_per_request: Some(Some(0)),
            ..Default::default()
        },
        SettingsPatch {
            allowed_companies: Some(Some(vec![])),
            ..Default::default()
        },
        SettingsPatch {
            priority: Some(i64::MAX),
            ..Default::default()
        },
    ] {
        assert!(matches!(
            env.store.update_settings(&k, &bad).await,
            Err(CatalogError::Invalid(_))
        ));
    }
}

#[tokio::test]
async fn prices_and_tiers_need_sources_and_never_default_to_free() {
    let env = Env::new().await;
    let acc = env.account(ProviderKind::Gemini).await;
    env.store
        .apply_listing(acc, &[model("gemini-flash")])
        .await
        .unwrap();
    let k = ModelKey::new(acc, "gemini-flash");

    let tier = |tier, limit: Option<&str>, url: Option<&str>| TierInput {
        tier,
        limit_text: limit.map(Into::into),
        source_url: url.map(Into::into),
        as_of: None,
    };
    let err = |r: Result<_, CatalogError>| matches!(r, Err(CatalogError::Invalid(_)));
    assert!(err(env
        .store
        .set_access_tier(&k, &tier(AccessTier::FreeUnlimitedClaimed, None, None))
        .await));
    assert!(err(env
        .store
        .set_access_tier(
            &k,
            &tier(
                AccessTier::FreeDailyLimit,
                None,
                Some("https://ai.google.dev/pricing")
            )
        )
        .await));
    assert!(err(env
        .store
        .set_access_tier(&k, &tier(AccessTier::Local, None, None))
        .await));
    assert!(err(env
        .store
        .set_access_tier(&k, &tier(AccessTier::PromoCredits, None, Some("not a url")))
        .await));

    let e = env
        .store
        .set_access_tier(
            &k,
            &tier(
                AccessTier::FreeDailyLimit,
                Some("1500 requests per day"),
                Some("https://ai.google.dev/pricing"),
            ),
        )
        .await
        .unwrap();
    assert_eq!(e.access.tier, AccessTier::FreeDailyLimit);
    assert_eq!(e.access.source, Some(Source::Manual));
    assert_eq!(e.access.as_of, Some(env.now()));
    assert_eq!(
        e.access.limit_text.as_deref(),
        Some("1500 requests per day")
    );

    let e = env
        .store
        .set_access_tier(&k, &tier(AccessTier::Unknown, Some("x"), None))
        .await
        .unwrap();
    assert_eq!(e.access, aai_models::TierInfo::default());
    let e = env
        .store
        .set_access_tier(&k, &tier(AccessTier::Paid, None, None))
        .await
        .unwrap();
    assert_eq!(e.access.tier, AccessTier::Paid);

    let mut p = PriceInput {
        input_per_mtok: -1.0,
        output_per_mtok: 1.0,
        cached_input_per_mtok: None,
        currency: "USD".into(),
        source_url: None,
        as_of: None,
    };
    assert!(err(env.store.set_price(&k, Some(&p)).await));
    p.input_per_mtok = 0.3;
    p.currency = "US dollars".into();
    assert!(err(env.store.set_price(&k, Some(&p)).await));
    p.currency = "usd".into();
    let e = env.store.set_price(&k, Some(&p)).await.unwrap();
    assert_eq!(e.pricing.as_ref().unwrap().source, Source::Manual);
    let e = env.store.set_price(&k, None).await.unwrap();
    assert!(e.pricing.is_none());
    assert!(matches!(
        env.store.set_price(&ModelKey::new(acc, "nope"), None).await,
        Err(CatalogError::NotFound { .. })
    ));
}
