use crate::{company, count, create, employee, note, project, service, task};
use aai_memory::embed::Embedder;
use aai_memory::{HashingEmbedder, Kind, MemoryError, Query, SemanticStatus};

#[tokio::test]
async fn personal_memory_never_leaks_to_another_employee() {
    let (_db, svc) = service().await;
    let (alice, bob) = (employee(), employee());
    let secret_plan = create(
        &svc,
        note(
            alice,
            Kind::Research,
            "Alice's draft pricing experiment targets enterprise customers.",
        ),
    )
    .await;
    create(
        &svc,
        note(
            bob,
            Kind::Research,
            "Bob is evaluating a new pricing page layout.",
        ),
    )
    .await;

    for text in [
        "pricing experiment enterprise",
        "pricing",
        "Alice draft",
        "",
    ] {
        let hits = svc.search(Query::new(text, [bob])).await.unwrap();
        assert!(
            hits.memories().all(|m| m.scope == bob),
            "query {text:?} leaked across employees"
        );
        assert!(hits.memories().all(|m| m.id != secret_plan.id));
    }
    let hits = svc
        .search(Query::new("pricing experiment enterprise", [alice]))
        .await
        .unwrap();
    assert_eq!(hits.hits[0].memory.id, secret_plan.id);
}

#[tokio::test]
async fn project_memories_do_not_leak_across_projects() {
    let (_db, svc) = service().await;
    let (apollo, zephyr) = (project(), project());
    let shared_company = company();
    create(
        &svc,
        note(
            apollo,
            Kind::Architecture,
            "Apollo's ingestion service shards by tenant id.",
        ),
    )
    .await;
    create(
        &svc,
        note(
            zephyr,
            Kind::Architecture,
            "Zephyr's ingestion service shards by region.",
        ),
    )
    .await;
    create(
        &svc,
        note(
            shared_company,
            Kind::Convention,
            "Every ingestion service must expose a health endpoint.",
        ),
    )
    .await;

    let hits = svc
        .search(Query::new(
            "ingestion service shards",
            [zephyr, shared_company],
        ))
        .await
        .unwrap();
    assert_eq!(hits.hits.len(), 2);
    assert!(
        hits.memories()
            .all(|m| m.scope == zephyr || m.scope == shared_company)
    );
    assert!(hits.memories().all(|m| !m.content.contains("Apollo")));

    // A company scope and the shared scope of the same company are distinct.
    let aai_memory::Scope::Company(cid) = shared_company else {
        unreachable!()
    };
    let hits = svc
        .search(Query::new("ingestion", [aai_memory::Scope::Shared(cid)]))
        .await
        .unwrap();
    assert!(hits.hits.is_empty());

    assert!(matches!(
        svc.search(Query::new("ingestion", [])).await,
        Err(MemoryError::Invalid(_))
    ));
    assert!(matches!(
        svc.search(Query::new("ingestion", [apollo]).limit(0)).await,
        Err(MemoryError::Invalid(_))
    ));
}

#[tokio::test]
async fn ranking_orders_by_relevance_then_importance_and_explains_itself() {
    let (db, svc) = service().await;
    let scope = project();
    let on_topic = create(
        &svc,
        note(
            scope,
            Kind::Solution,
            "Fix the flaky login test by waiting for the session cookie before asserting.",
        )
        .title("Flaky login test"),
    )
    .await;
    let partly = create(
        &svc,
        note(
            scope,
            Kind::Fact,
            "The login page is rendered on the server.",
        ),
    )
    .await;
    create(
        &svc,
        note(
            scope,
            Kind::Fact,
            "Quarterly planning happens in the first week of each quarter.",
        ),
    )
    .await;

    let results = svc
        .search(Query::new("flaky login test", [scope]))
        .await
        .unwrap();
    assert_eq!(
        results.semantic,
        SemanticStatus::Used(HashingEmbedder::default().id().to_string())
    );
    let ids: Vec<_> = results.memories().map(|m| m.id).collect();
    assert_eq!(ids[0], on_topic.id);
    assert_eq!(ids[1], partly.id);
    assert!(
        !results.memories().any(|m| m.content.contains("Quarterly")),
        "unrelated memories are not returned"
    );

    for hit in &results.hits {
        let b = hit.breakdown;
        assert_eq!(hit.score, b.total);
        for c in [
            b.keyword,
            b.semantic,
            b.importance,
            b.recency,
            b.frequency,
            b.scope_proximity,
        ] {
            assert!((0.0..=1.0).contains(&c), "component out of range: {b:?}");
        }
        assert!(b.bm25.is_some_and(|x| x < 0.0));
        assert!(b.cosine.is_some());
        let w = svc.config().search_weights;
        let expected = w.keyword * b.keyword
            + w.semantic * b.semantic
            + w.importance * b.importance
            + w.recency * b.recency
            + w.frequency * b.frequency
            + w.scope * b.scope_proximity;
        assert!((expected - b.total).abs() < 1e-6);
    }
    assert!(
        (results.hits[0].breakdown.keyword - 1.0).abs() < 1e-6,
        "best keyword hit normalises to 1"
    );
    assert!(results.hits[0].breakdown.keyword > results.hits[1].breakdown.keyword);
    assert!(results.hits.windows(2).all(|w| w[0].score >= w[1].score));

    // Same text and relevance, different importance: the important one first.
    let other = project();
    let minor = create(
        &svc,
        note(other, Kind::Fact, "Cache invalidation uses versioned keys.").importance(0.1),
    )
    .await;
    let major = create(
        &svc,
        note(
            other,
            Kind::Convention,
            "Cache invalidation uses versioned keys.",
        )
        .importance(0.9),
    )
    .await;
    let r = svc
        .search(Query::new("cache invalidation", [other]))
        .await
        .unwrap();
    assert_eq!(
        r.memories().map(|m| m.id).collect::<Vec<_>>(),
        vec![major.id, minor.id]
    );

    // Same text and importance, one untouched for a year: the recent one first.
    let third = project();
    let old = create(
        &svc,
        note(
            third,
            Kind::Fact,
            "Feature flags are evaluated at the edge.",
        ),
    )
    .await;
    let recent = create(
        &svc,
        note(
            third,
            Kind::Convention,
            "Feature flags are evaluated at the edge.",
        ),
    )
    .await;
    sqlx::query("UPDATE memories SET created_at = '2020-01-01T00:00:00.000000Z', updated_at = '2020-01-01T00:00:00.000000Z' WHERE id = ?")
        .bind(old.id.to_string())
        .execute(db.pool())
        .await
        .unwrap();
    let r = svc
        .search(Query::new("feature flags", [third]))
        .await
        .unwrap();
    assert_eq!(
        r.memories().map(|m| m.id).collect::<Vec<_>>(),
        vec![recent.id, old.id]
    );
    assert!(r.hits[1].breakdown.recency < 0.01);
    assert!(r.hits[0].breakdown.recency > 0.99);
}

#[tokio::test]
async fn closer_scopes_outrank_distant_ones_and_filters_apply() {
    let (_db, svc) = service().await;
    let (t, p, c) = (task(), project(), company());
    let in_task = create(
        &svc,
        note(
            t,
            Kind::Discovery,
            "The export endpoint times out above ten thousand rows.",
        ),
    )
    .await;
    let in_company = create(
        &svc,
        note(
            c,
            Kind::KnownBug,
            "The export endpoint times out above ten thousand rows.",
        )
        .tags(["export"]),
    )
    .await;
    create(
        &svc,
        note(p, Kind::Fact, "The export endpoint streams CSV.").tags(["export", "csv"]),
    )
    .await;

    let r = svc
        .search(Query::new("export endpoint times out", [t, p, c]))
        .await
        .unwrap();
    assert_eq!(r.hits[0].memory.id, in_task.id);
    assert!((r.hits[0].breakdown.scope_proximity - 1.0).abs() < 1e-6);
    let company_hit = r
        .hits
        .iter()
        .find(|h| h.memory.id == in_company.id)
        .unwrap();
    assert!(company_hit.breakdown.scope_proximity < 0.5);

    let r = svc
        .search(Query::new("export endpoint", [t, p, c]).kinds([Kind::KnownBug]))
        .await
        .unwrap();
    assert_eq!(
        r.memories().map(|m| m.id).collect::<Vec<_>>(),
        vec![in_company.id]
    );
    let r = svc
        .search(Query::new("export endpoint", [t, p, c]).tags(["EXPORT", "csv"]))
        .await
        .unwrap();
    assert_eq!(r.hits.len(), 1);
    assert!(r.hits[0].memory.content.contains("CSV"));

    // No text: the most important memories of the scopes.
    let r = svc.search(Query::new("  ", [t, p, c])).await.unwrap();
    assert_eq!(r.hits.len(), 3);
    assert_eq!(r.semantic, SemanticStatus::NoQueryText);
}

#[tokio::test]
async fn searching_records_access_only_for_returned_results() {
    let (_db, svc) = service().await;
    let scope = employee();
    let best = create(
        &svc,
        note(
            scope,
            Kind::Skill,
            "Bisect regressions with git bisect run and a failing test.",
        )
        .title("git bisect"),
    )
    .await;
    let other = create(
        &svc,
        note(
            scope,
            Kind::Skill,
            "Rebase feature branches before opening a pull request; never bisect on main.",
        ),
    )
    .await;

    let r = svc
        .search(Query::new("git bisect", [scope]).limit(1))
        .await
        .unwrap();
    assert_eq!(r.hits.len(), 1);
    assert_eq!(r.hits[0].memory.id, best.id);
    svc.search(Query::new("git bisect", [scope]).limit(1))
        .await
        .unwrap();

    let best_now = svc.get(best.id).await.unwrap().unwrap();
    assert_eq!(best_now.access_count, 2);
    assert!(best_now.last_accessed_at.is_some());
    let other_now = svc.get(other.id).await.unwrap().unwrap();
    assert_eq!(other_now.access_count, 0);
    assert_eq!(other_now.last_accessed_at, None);
    assert_eq!(
        svc.get(best.id).await.unwrap().unwrap().access_count,
        2,
        "get does not count as an access"
    );
}

#[tokio::test]
async fn hostile_query_text_is_plain_text() {
    let (db, svc) = service().await;
    let scope = employee();
    let m = create(
        &svc,
        note(
            scope,
            Kind::Fact,
            "Unbalanced \"quotes and (parentheses are fine in C++ code - really.",
        ),
    )
    .await;
    let hostile = [
        "\"",
        "\"unbalanced",
        "'; DROP TABLE memories; --",
        "*",
        "quotes*",
        "-quotes",
        "NOT quotes",
        "quotes OR",
        "OR",
        "AND AND",
        "quotes AND NOT",
        "NEAR(quotes parentheses, 2)",
        "title:quotes",
        "nosuchcolumn:quotes",
        "{title content}: quotes",
        "(((",
        "quotes)",
        "^quotes",
        "quotes + parentheses",
        "a\"b\"c",
        "\\",
        "%_%",
        "C++ - really?",
        "🙂 émoji ünïcode 日本語",
        "\0null",
        "",
    ];
    for text in hostile {
        let r = svc.search(Query::new(text, [scope])).await;
        assert!(r.is_ok(), "query {text:?} failed: {r:?}");
    }
    // Operators are neutralised, not obeyed: `-quotes` and `NOT quotes` still find the memory.
    for text in ["-quotes", "NOT quotes", "nosuchcolumn:quotes", "quotes*"] {
        let r = svc.search(Query::new(text, [scope])).await.unwrap();
        assert_eq!(r.hits.first().map(|h| h.memory.id), Some(m.id), "{text:?}");
    }
    // Storing such text exercises the same path through dedupe.
    for content in [
        "Use \"double quotes\" AND 'single' OR * wildcards NOT -dashes in NEAR(queries) safely.",
        "title: (the parser) ^must* not \"choke",
    ] {
        create(&svc, note(scope, Kind::Fact, content)).await;
    }
    assert_eq!(count(&db, "SELECT COUNT(*) FROM memories").await, 3);
}
