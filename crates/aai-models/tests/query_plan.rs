//! The common catalogue filters must use indexes, not scan `model_catalog`.
//!
//! The app never runs `ANALYZE`, so the planner picks the same plan at any
//! size; the seed is there so every query also runs against real rows.

mod common;

use aai_gateway::ProviderKind;
use aai_models::{AccessTier, Capability, ModelQuery, Scope, SortKey};
use chrono::Duration;
use common::{Env, model};

/// Problems with a plan: a plain scan of the catalogue, or a missing index.
fn problems(plan: &[String], index: Option<&str>) -> Vec<String> {
    let mut out = Vec::new();
    for line in plan {
        if let Some(rest) = line.strip_prefix("SCAN ") {
            let table = rest.split_whitespace().next().unwrap_or("");
            if matches!(table, "m" | "model_catalog" | "c" | "model_capabilities")
                && !rest.contains(" USING ")
            {
                out.push(format!("full scan: {line}"));
            }
        }
    }
    if let Some(ix) = index
        && !plan.iter().any(|l| l.contains(ix))
    {
        out.push(format!("does not use {ix}"));
    }
    out
}

async fn busy() -> (Env, Scope) {
    let env = Env::new().await;
    let acc = env.account(ProviderKind::OpenRouter).await;
    let models: Vec<_> = (0..300)
        .map(|i| model(&format!("vendor/model-{i}")))
        .collect();
    env.store.apply_listing(acc, &models).await.unwrap();
    env.advance(Duration::days(1));
    (env, acc)
}

#[tokio::test]
async fn common_filters_use_indexes() {
    let (env, acc) = busy().await;
    let q = |f: &dyn Fn(&mut ModelQuery)| {
        let mut q = ModelQuery::default();
        f(&mut q);
        q
    };
    let cases: Vec<(&str, ModelQuery, Option<&str>)> = vec![
        (
            "by name, unfiltered",
            ModelQuery::default(),
            Some("idx_model_catalog_name"),
        ),
        (
            "provider",
            q(&|q| q.provider = Some(ProviderKind::OpenRouter)),
            Some("idx_model_catalog_key"),
        ),
        (
            "account",
            q(&|q| q.account = acc.account_id()),
            Some("idx_model_catalog_account"),
        ),
        (
            "family",
            q(&|q| q.family = Some("llama".into())),
            Some("idx_model_catalog_family"),
        ),
        (
            "favourite",
            q(&|q| q.favourite = Some(true)),
            Some("idx_model_catalog_favourite"),
        ),
        (
            "enabled",
            q(&|q| q.enabled = Some(true)),
            Some("idx_model_catalog_enabled"),
        ),
        (
            "available",
            q(&|q| q.available = Some(true)),
            Some("idx_model_catalog_available"),
        ),
        (
            "local",
            q(&|q| q.local = Some(true)),
            Some("idx_model_catalog_local"),
        ),
        (
            "tier",
            q(&|q| q.tier = Some(AccessTier::Paid)),
            Some("idx_model_catalog_tier"),
        ),
        (
            "capability",
            q(&|q| q.capabilities = vec![Capability::Tools]),
            Some("idx_model_capabilities_filter"),
        ),
        (
            "newest",
            q(&|q| q.sort = SortKey::Newest),
            Some("idx_model_catalog_first_seen"),
        ),
        (
            "new since last week, newest first (the screen's \"new\" view)",
            q(&|q| {
                q.new_since = Some(chrono::Utc::now() - Duration::days(7));
                q.sort = SortKey::Newest;
            }),
            Some("idx_model_catalog_first_seen"),
        ),
        (
            // Sorted by name the planner walks the name index instead: no
            // full scan, and it stops at the page limit.
            "new since last week, by name",
            q(&|q| q.new_since = Some(chrono::Utc::now() - Duration::days(7))),
            None,
        ),
        (
            "priority",
            q(&|q| q.sort = SortKey::Priority),
            Some("idx_model_catalog_priority"),
        ),
        (
            "provider + available + capability",
            q(&|q| {
                q.provider = Some(ProviderKind::OpenRouter);
                q.available = Some(true);
                q.capabilities = vec![Capability::Vision];
            }),
            None,
        ),
    ];
    let mut failures = Vec::new();
    for (name, query, index) in cases {
        let plan = env.store.explain(&query).await.unwrap();
        // The query itself must run, too.
        env.store.search(&query).await.unwrap();
        let found = problems(&plan, index);
        if !found.is_empty() {
            failures.push(format!("{name}: {}\n  plan: {plan:#?}", found.join("; ")));
        }
    }
    assert!(
        failures.is_empty(),
        "catalogue queries lost their indexes:\n{}",
        failures.join("\n")
    );
}

#[tokio::test]
async fn the_detector_catches_a_full_scan() {
    let (env, _) = busy().await;
    let rows = sqlx::query(
        "EXPLAIN QUERY PLAN SELECT id FROM model_catalog m WHERE m.tier_limit_text = 'x'",
    )
    .fetch_all(env.db.pool())
    .await
    .unwrap();
    let plan: Vec<String> = rows
        .iter()
        .map(|r| sqlx::Row::get::<String, _>(r, "detail"))
        .collect();
    assert!(!problems(&plan, None).is_empty(), "{plan:?}");
}
