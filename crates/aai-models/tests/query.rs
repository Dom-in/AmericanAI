mod common;

use aai_gateway::{ProviderKind, Support};
use aai_models::{
    AccessTier, Capability, ManualModel, ModelKey, ModelQuery, SettingsPatch, SortKey, TierInput,
};
use chrono::Duration;
use common::{Env, model, priced, rich};

async fn seeded() -> (Env, aai_models::Scope, aai_models::Scope) {
    let env = Env::new().await;
    let or = env.account(ProviderKind::OpenRouter).await;
    let ol = env.account(ProviderKind::Ollama).await;
    env.store
        .apply_listing(
            or,
            &[
                priced("openai/gpt-4o", 2.5, 10.0),
                priced("anthropic/claude-haiku", 1.0, 5.0),
                rich("google/gemini-pro", 1_000_000),
                model("text-embedding-3-small"),
            ],
        )
        .await
        .unwrap();
    env.advance(Duration::days(1));
    env.store
        .apply_listing(ol, &[rich("llama3.1:8b", 128_000), model("qwen2.5:7b")])
        .await
        .unwrap();
    (env, or, ol)
}

fn ids(p: &aai_models::ModelPage) -> Vec<&str> {
    p.items.iter().map(|e| e.model_id.as_str()).collect()
}

#[tokio::test]
async fn filters() {
    let (env, or, ol) = seeded().await;
    let s = &env.store;
    let q = |f: fn(&mut ModelQuery)| {
        let mut q = ModelQuery::default();
        f(&mut q);
        q
    };
    assert_eq!(s.search(&ModelQuery::default()).await.unwrap().total, 6);
    let p = s
        .search(&q(|q| q.provider = Some(ProviderKind::Ollama)))
        .await
        .unwrap();
    assert_eq!(p.total, 2);
    let p = s
        .search(&ModelQuery {
            account: or.account_id(),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(p.total, 4);
    let p = s
        .search(&q(|q| q.family = Some("Claude".into())))
        .await
        .unwrap();
    assert_eq!(ids(&p), vec!["anthropic/claude-haiku"]);
    let p = s
        .search(&q(|q| q.capabilities = vec![Capability::Tools]))
        .await
        .unwrap();
    assert_eq!(ids(&p), vec!["google/gemini-pro", "llama3.1:8b"]);
    let p = s
        .search(&q(|q| {
            q.capabilities = vec![Capability::Tools, Capability::Vision]
        }))
        .await
        .unwrap();
    assert_eq!(p.total, 0, "vision is a known no");
    let p = s
        .search(&q(|q| q.capabilities = vec![Capability::Embeddings]))
        .await
        .unwrap();
    assert_eq!(
        ids(&p),
        vec!["text-embedding-3-small"],
        "inferred yes counts as yes"
    );
    let p = s
        .search(&q(|q| q.tier = Some(AccessTier::Local)))
        .await
        .unwrap();
    assert_eq!(p.total, 2);
    let p = s
        .search(&q(|q| q.tier = Some(AccessTier::Unknown)))
        .await
        .unwrap();
    assert_eq!(p.total, 4);
    let p = s.search(&q(|q| q.local = Some(true))).await.unwrap();
    assert_eq!(p.total, 2);
    let p = s
        .search(&q(|q| q.text = Some("GEMINI".into())))
        .await
        .unwrap();
    assert_eq!(ids(&p), vec!["google/gemini-pro"]);
    let p = s.search(&q(|q| q.text = Some("%".into()))).await.unwrap();
    assert_eq!(p.total, 0, "wildcards are literal");
    let p = s
        .search(&q(|q| q.text = Some("llama".into())))
        .await
        .unwrap();
    assert_eq!(ids(&p), vec!["llama3.1:8b"], "matches family too");

    let k = ModelKey::new(ol, "qwen2.5:7b");
    s.update_settings(
        &k,
        &SettingsPatch {
            favourite: Some(true),
            enabled: Some(false),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(
        ids(&s.search(&q(|q| q.favourite = Some(true))).await.unwrap()),
        vec!["qwen2.5:7b"]
    );
    assert_eq!(
        s.search(&q(|q| q.enabled = Some(true)))
            .await
            .unwrap()
            .total,
        5
    );
    s.apply_listing(ol, &[rich("llama3.1:8b", 128_000)])
        .await
        .unwrap();
    assert_eq!(
        ids(&s.search(&q(|q| q.available = Some(false))).await.unwrap()),
        vec!["qwen2.5:7b"]
    );
    let combined = ModelQuery {
        provider: Some(ProviderKind::Ollama),
        available: Some(true),
        local: Some(true),
        capabilities: vec![Capability::Streaming],
        ..Default::default()
    };
    assert_eq!(
        ids(&s.search(&combined).await.unwrap()),
        vec!["llama3.1:8b"]
    );
}

#[tokio::test]
async fn sorting() {
    let (env, or, _) = seeded().await;
    let s = &env.store;
    let sorted = |k| ModelQuery {
        sort: k,
        ..Default::default()
    };
    let p = s.search(&sorted(SortKey::InputPrice)).await.unwrap();
    // Local models (0) first, then by price; unknown prices last.
    assert_eq!(&ids(&p)[2..4], &["anthropic/claude-haiku", "openai/gpt-4o"]);
    assert!(p.items[4].pricing.is_none() && p.items[5].pricing.is_none());
    let p = s.search(&sorted(SortKey::Context)).await.unwrap();
    assert_eq!(&ids(&p)[..2], &["google/gemini-pro", "llama3.1:8b"]);
    let p = s.search(&sorted(SortKey::Newest)).await.unwrap();
    assert!(p.items[0].local && p.items[1].local);
    let p = s.search(&sorted(SortKey::Name)).await.unwrap();
    let names: Vec<_> = p
        .items
        .iter()
        .map(|e| e.display_name.to_lowercase())
        .collect();
    let mut expect = names.clone();
    expect.sort();
    assert_eq!(names, expect);
    s.update_settings(
        &ModelKey::new(or, "openai/gpt-4o"),
        &SettingsPatch {
            priority: Some(1),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let p = s.search(&sorted(SortKey::Priority)).await.unwrap();
    assert_eq!(ids(&p)[0], "openai/gpt-4o");
}

#[tokio::test]
async fn pagination_is_bounded_and_reports_more() {
    let env = Env::new().await;
    let acc = env.account(ProviderKind::Perplexity).await;
    for i in 0..7 {
        env.store
            .add_manual(
                acc,
                &ManualModel {
                    model_id: format!("m{i}"),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
    }
    let q = |offset| ModelQuery {
        limit: Some(3),
        offset: Some(offset),
        ..Default::default()
    };
    let p = env.store.search(&q(0)).await.unwrap();
    assert_eq!(
        (ids(&p), p.total, p.has_more),
        (vec!["m0", "m1", "m2"], 7, true)
    );
    let p = env.store.search(&q(6)).await.unwrap();
    assert_eq!((ids(&p), p.has_more), (vec!["m6"], false));
    let p = env
        .store
        .search(&ModelQuery {
            limit: Some(5000),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(p.limit, aai_models::query::MAX_LIMIT);
}

#[tokio::test]
async fn tier_filter_matches_owner_entered_tiers() {
    let env = Env::new().await;
    let acc = env.account(ProviderKind::Groq).await;
    env.store
        .apply_listing(acc, &[model("a"), model("b")])
        .await
        .unwrap();
    env.store
        .set_access_tier(
            &ModelKey::new(acc, "a"),
            &TierInput {
                tier: AccessTier::FreeTrial,
                limit_text: None,
                source_url: Some("https://example.com/free".into()),
                as_of: None,
            },
        )
        .await
        .unwrap();
    let p = env
        .store
        .search(&ModelQuery {
            tier: Some(AccessTier::FreeTrial),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(ids(&p), vec!["a"]);
    assert_eq!(
        p.items[0].capabilities.support(Capability::Tools),
        Support::Unknown
    );
}
