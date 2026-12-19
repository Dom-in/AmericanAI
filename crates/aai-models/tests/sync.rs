mod common;

use aai_gateway::{InfoSource, Pricing, ProviderKind, Support};
use aai_models::{
    AccessTier, Capability, ModelKey, ModelQuery, Origin, SettingsPatch, Source, SyncOutcome,
};
use chrono::Duration;
use common::{Env, model, priced, rich, t0};

#[tokio::test]
async fn first_listing_adds_models_with_family_details_and_unknown_tier() {
    let env = Env::new().await;
    let acc = env.account(ProviderKind::OpenRouter).await;
    let report = env
        .store
        .apply_listing(
            acc,
            &[
                rich("anthropic/claude-sonnet-4.5", 200_000),
                priced("meta-llama/llama-3.3-70b", 0.1, 0.3),
            ],
        )
        .await
        .unwrap();
    assert_eq!(report.listed, 2);
    assert_eq!(report.added.len(), 2);
    assert!(report.marked_unavailable.is_empty());

    let c = env
        .store
        .require(&ModelKey::new(acc, "anthropic/claude-sonnet-4.5"))
        .await
        .unwrap();
    assert_eq!(c.family, "claude");
    assert_eq!(c.display_name, "anthropic/claude-sonnet-4.5 (display)");
    assert_eq!(c.context_window, Some(200_000));
    assert_eq!(c.max_output_tokens, Some(50_000));
    assert_eq!(c.origin, Origin::Discovered);
    assert!(c.available && c.settings.enabled && !c.settings.favourite);
    assert_eq!(c.first_seen_at, t0());
    assert_eq!(c.access.tier, AccessTier::Unknown, "never free by default");
    assert_eq!(c.access.source, None);
    assert!(c.pricing.is_none(), "no price reported, none invented");
    let tools = c.capabilities.get(Capability::Tools);
    assert_eq!(
        (tools.support, tools.source),
        (Support::Yes, Source::ProviderApi)
    );
    assert_eq!(c.capabilities.support(Capability::Vision), Support::No);
    assert_eq!(c.capabilities.support(Capability::Rerank), Support::Unknown);

    let l = env
        .store
        .require(&ModelKey::new(acc, "meta-llama/llama-3.3-70b"))
        .await
        .unwrap();
    assert_eq!(l.family, "llama");
    let p = l.pricing.unwrap();
    assert_eq!((p.input_per_mtok, p.output_per_mtok), (0.1, 0.3));
    assert_eq!(p.currency, "USD");
    assert_eq!(p.source, Source::ProviderApi);
    assert_eq!(p.as_of, t0());
}

#[tokio::test]
async fn absent_models_become_unavailable_but_keep_settings_and_return_later() {
    let env = Env::new().await;
    let acc = env.account(ProviderKind::OpenAi).await;
    env.store
        .apply_listing(acc, &[model("gpt-a"), model("gpt-b")])
        .await
        .unwrap();
    let b = ModelKey::new(acc, "gpt-b");
    env.store
        .update_settings(
            &b,
            &SettingsPatch {
                favourite: Some(true),
                priority: Some(5),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    env.advance(Duration::hours(1));
    let gone_at = env.now();
    let r = env
        .store
        .apply_listing(acc, &[model("gpt-a")])
        .await
        .unwrap();
    assert_eq!(r.marked_unavailable, vec!["gpt-b".to_string()]);
    let e = env.store.require(&b).await.unwrap();
    assert!(!e.available);
    assert_eq!(e.unavailable_since, Some(gone_at));
    assert!(e.settings.favourite, "favourite survives");
    assert_eq!(e.settings.priority, 5);

    // A second listing without it does not move unavailable_since.
    env.advance(Duration::hours(1));
    let r = env
        .store
        .apply_listing(acc, &[model("gpt-a")])
        .await
        .unwrap();
    assert!(r.marked_unavailable.is_empty());
    assert_eq!(
        env.store.require(&b).await.unwrap().unavailable_since,
        Some(gone_at)
    );

    env.advance(Duration::hours(1));
    let r = env
        .store
        .apply_listing(acc, &[model("gpt-a"), model("gpt-b")])
        .await
        .unwrap();
    assert_eq!(r.returned, vec!["gpt-b".to_string()]);
    let e = env.store.require(&b).await.unwrap();
    assert!(e.available && e.unavailable_since.is_none() && e.settings.favourite);
    assert_eq!(e.first_seen_at, t0(), "first seen is kept");
}

#[tokio::test]
async fn a_failed_listing_marks_nothing_and_is_recorded() {
    let env = Env::new().await;
    let acc = env.account(ProviderKind::Anthropic).await;
    env.store
        .apply_listing(acc, &[model("claude-x")])
        .await
        .unwrap();
    env.advance(Duration::minutes(5));
    let out = env
        .store
        .sync(acc, Err::<&[aai_gateway::ModelInfo], _>("401 invalid key"))
        .await
        .unwrap();
    assert_eq!(
        out,
        SyncOutcome::ListingFailed {
            error: "401 invalid key".into()
        }
    );
    let e = env
        .store
        .require(&ModelKey::new(acc, "claude-x"))
        .await
        .unwrap();
    assert!(e.available && e.unavailable_since.is_none());
    let st = env.store.listing_status(acc).await.unwrap().unwrap();
    assert_eq!(st.consecutive_failures, 1);
    assert_eq!(st.last_error.as_deref(), Some("401 invalid key"));
    assert_eq!(st.last_success_at, Some(t0()));
    assert_eq!(st.last_count, Some(1));

    env.store
        .sync(acc, Err::<&[aai_gateway::ModelInfo], _>(""))
        .await
        .unwrap();
    let st = env.store.listing_status(acc).await.unwrap().unwrap();
    assert_eq!(st.consecutive_failures, 2);
    assert_eq!(
        st.last_error.as_deref(),
        Some("listing failed (no message)")
    );

    let ok = env
        .store
        .sync(acc, Ok::<_, String>(&[model("claude-x")][..]))
        .await
        .unwrap();
    assert!(matches!(ok, SyncOutcome::Applied(_)));
    let st = env.store.listing_status(acc).await.unwrap().unwrap();
    assert_eq!(st.consecutive_failures, 0);
}

#[tokio::test]
async fn new_since_last_week_uses_first_seen() {
    let env = Env::new().await;
    let acc = env.account(ProviderKind::Groq).await;
    env.store
        .apply_listing(acc, &[model("old-1")])
        .await
        .unwrap();
    env.advance(Duration::days(10));
    env.store
        .apply_listing(acc, &[model("old-1"), model("new-1")])
        .await
        .unwrap();
    let page = env
        .store
        .search(&ModelQuery {
            new_since: Some(env.now() - Duration::days(7)),
            ..Default::default()
        })
        .await
        .unwrap();
    let ids: Vec<_> = page.items.iter().map(|e| e.model_id.as_str()).collect();
    assert_eq!(ids, vec!["new-1"]);
}

#[tokio::test]
async fn owner_values_survive_rediscovery() {
    let env = Env::new().await;
    let acc = env.account(ProviderKind::Together).await;
    env.store
        .apply_listing(acc, &[priced("qwen-x", 1.0, 2.0)])
        .await
        .unwrap();
    let k = ModelKey::new(acc, "qwen-x");
    env.store
        .edit_model(
            &k,
            &aai_models::ManualPatch {
                display_name: Some("My Qwen".into()),
                context_window: Some(Some(32_000)),
                capabilities: vec![(Capability::Tools, Support::No)],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    env.store
        .set_price(
            &k,
            Some(&aai_models::PriceInput {
                input_per_mtok: 0.5,
                output_per_mtok: 0.7,
                cached_input_per_mtok: Some(0.05),
                currency: "eur".into(),
                source_url: Some("https://example.com/pricing".into()),
                as_of: None,
            }),
        )
        .await
        .unwrap();
    let mut relisted = rich("qwen-x", 128_000);
    relisted.pricing = Some(Pricing {
        input_per_mtok: 9.0,
        output_per_mtok: 9.0,
        source: InfoSource::Provider,
    });
    env.store.apply_listing(acc, &[relisted]).await.unwrap();
    let e = env.store.require(&k).await.unwrap();
    assert_eq!(e.display_name, "My Qwen");
    assert_eq!(e.context_window, Some(32_000));
    let tools = e.capabilities.get(Capability::Tools);
    assert_eq!((tools.support, tools.source), (Support::No, Source::Manual));
    assert_eq!(e.capabilities.support(Capability::Streaming), Support::Yes);
    let p = e.pricing.unwrap();
    assert_eq!(
        (p.input_per_mtok, p.currency.as_str(), p.source),
        (0.5, "EUR", Source::Manual)
    );
    assert_eq!(p.cached_input_per_mtok, Some(0.05));

    // Unpinning lets discovery manage the details again.
    env.store.unpin_details(&k).await.unwrap();
    env.store
        .apply_listing(acc, &[rich("qwen-x", 128_000)])
        .await
        .unwrap();
    let e = env.store.require(&k).await.unwrap();
    assert_eq!(e.context_window, Some(128_000));
    assert_eq!(e.display_name, "qwen-x (display)");
}

#[tokio::test]
async fn names_fill_unknown_capabilities_labelled_inferred() {
    let env = Env::new().await;
    let acc = env.account(ProviderKind::Mistral).await;
    env.store
        .apply_listing(acc, &[model("mistral-embed")])
        .await
        .unwrap();
    let e = env
        .store
        .require(&ModelKey::new(acc, "mistral-embed"))
        .await
        .unwrap();
    let v = e.capabilities.get(Capability::Embeddings);
    assert_eq!(v.support, Support::Yes);
    assert!(v.is_inferred());
    assert_eq!(e.family, "mistral");
}

#[tokio::test]
async fn bad_and_duplicate_ids_are_reported_not_dropped_silently() {
    let env = Env::new().await;
    let acc = env.account(ProviderKind::Custom).await;
    let r = env
        .store
        .apply_listing(
            acc,
            &[
                model("ok"),
                model("   "),
                model("ok"),
                priced("neg", -1.0, 1.0),
            ],
        )
        .await
        .unwrap();
    assert_eq!(r.listed, 2);
    assert_eq!(r.skipped.len(), 2);
    assert_eq!(r.rejected_prices, vec!["neg".to_string()]);
    assert!(
        env.store
            .require(&ModelKey::new(acc, "neg"))
            .await
            .unwrap()
            .pricing
            .is_none()
    );
}

#[tokio::test]
async fn local_providers_get_the_local_tier_and_zero_price() {
    let env = Env::new().await;
    let acc = env.account(ProviderKind::Ollama).await;
    env.store
        .apply_listing(acc, &[model("llama3.2:3b")])
        .await
        .unwrap();
    let e = env
        .store
        .require(&ModelKey::new(acc, "llama3.2:3b"))
        .await
        .unwrap();
    assert!(e.local);
    assert_eq!(e.access.tier, AccessTier::Local);
    assert_eq!(e.access.source, Some(Source::Local));
    let p = e.pricing.unwrap();
    assert_eq!((p.input_per_mtok, p.source), (0.0, Source::Local));
}

#[tokio::test]
async fn an_empty_successful_listing_marks_everything_unavailable_and_scopes_are_separate() {
    let env = Env::new().await;
    let a = env.account(ProviderKind::OpenAi).await;
    let b = env.account(ProviderKind::OpenAi).await;
    env.store.apply_listing(a, &[model("m1")]).await.unwrap();
    env.store.apply_listing(b, &[model("m1")]).await.unwrap();
    let r = env.store.apply_listing(a, &[]).await.unwrap();
    assert_eq!(r.marked_unavailable, vec!["m1".to_string()]);
    assert!(
        !env.store
            .require(&ModelKey::new(a, "m1"))
            .await
            .unwrap()
            .available
    );
    assert!(
        env.store
            .require(&ModelKey::new(b, "m1"))
            .await
            .unwrap()
            .available
    );
}

#[tokio::test]
async fn deleting_an_account_removes_its_entries() {
    let env = Env::new().await;
    let a = env.account(ProviderKind::OpenAi).await;
    env.store.apply_listing(a, &[model("m1")]).await.unwrap();
    sqlx::query("DELETE FROM provider_accounts WHERE id = ?")
        .bind(a.account_id().unwrap().to_string())
        .execute(env.db.pool())
        .await
        .unwrap();
    assert!(
        env.store
            .get(&ModelKey::new(a, "m1"))
            .await
            .unwrap()
            .is_none()
    );
    assert!(env.store.listing_status(a).await.unwrap().is_none());
}
