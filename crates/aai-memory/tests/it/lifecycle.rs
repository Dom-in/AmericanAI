use crate::{count, create, employee, fts_matches, note, project, service};
use aai_memory::{Kind, ListFilter, MemoryError, MemoryPatch, MemoryService, Query, Source};
use chrono::TimeDelta;

#[tokio::test]
async fn sqlite_build_includes_fts5() {
    let (db, _svc) = service().await;
    let enabled: i64 = sqlx::query_scalar("SELECT sqlite_compileoption_used('ENABLE_FTS5')")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(enabled, 1, "the bundled SQLite must be compiled with FTS5");
    let sql: String =
        sqlx::query_scalar("SELECT sql FROM sqlite_master WHERE name = 'memories_fts'")
            .fetch_one(db.pool())
            .await
            .unwrap();
    assert!(sql.to_lowercase().contains("using fts5"));
}

#[tokio::test]
async fn editing_keeps_the_prior_version() {
    let (db, svc) = service().await;
    let m = create(
        &svc,
        note(
            project(),
            Kind::Decision,
            "We will use PostgreSQL for the analytics store.",
        )
        .title("Analytics store"),
    )
    .await;

    let v2 = svc
        .update(
            m.id,
            MemoryPatch {
                content: Some("We will use ClickHouse for the analytics store.".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(v2.version, 2);
    assert!(v2.updated_at >= m.updated_at);
    let v3 = svc
        .update(
            m.id,
            MemoryPatch {
                importance: Some(0.9),
                tags: Some(vec!["Analytics".into()]),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(v3.version, 3);
    assert_eq!(v3.tags, vec!["analytics".to_string()]);

    let history = svc.history(m.id).await.unwrap();
    assert_eq!(
        history.iter().map(|v| v.version).collect::<Vec<_>>(),
        vec![1, 2]
    );
    assert_eq!(
        history[0].content,
        "We will use PostgreSQL for the analytics store."
    );
    assert_eq!(
        history[1].content,
        "We will use ClickHouse for the analytics store."
    );
    assert!((history[1].importance - 0.5).abs() < 1e-6);
    assert_eq!(history[0].valid_from, m.created_at);

    // The keyword index reflects only the current version.
    assert_eq!(fts_matches(&db, "postgresql").await, 0);
    assert_eq!(fts_matches(&db, "clickhouse").await, 1);

    // Changing only the expiry is not a new version; a no-op patch changes nothing.
    let later = aai_core::now() + TimeDelta::days(30);
    let v = svc
        .update(
            m.id,
            MemoryPatch {
                expires_at: Some(Some(later)),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(v.version, 3);
    assert!(v.expires_at.is_some());
    let v = svc.update(m.id, MemoryPatch::default()).await.unwrap();
    assert_eq!(v.version, 3);
    assert_eq!(svc.history(m.id).await.unwrap().len(), 2);

    assert!(matches!(
        svc.update(aai_memory::MemoryId::new(), MemoryPatch::default())
            .await,
        Err(MemoryError::NotFound(_))
    ));
}

#[tokio::test]
async fn superseded_memories_are_kept_but_not_retrieved() {
    let (_db, svc) = service().await;
    let scope = project();
    let old = create(
        &svc,
        note(
            scope,
            Kind::Decision,
            "Authentication uses session cookies stored server side.",
        ),
    )
    .await;
    let new = create(
        &svc,
        note(
            scope,
            Kind::Decision,
            "Authentication uses short lived JWT access tokens.",
        ),
    )
    .await;
    let updated = svc.supersede(old.id, new.id).await.unwrap();
    assert_eq!(updated.superseded_by, Some(new.id));

    let hits = svc
        .search(Query::new("authentication", [scope]))
        .await
        .unwrap();
    assert_eq!(
        hits.memories().map(|m| m.id).collect::<Vec<_>>(),
        vec![new.id]
    );
    let hits = svc
        .search(Query::new("authentication", [scope]).include_superseded(true))
        .await
        .unwrap();
    assert_eq!(hits.hits.len(), 2);

    assert!(
        svc.get(old.id).await.unwrap().is_some(),
        "the old memory still exists"
    );
    let listed = svc
        .list(ListFilter {
            scopes: vec![scope],
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(listed.total, 1);
    let listed = svc
        .list(ListFilter {
            scopes: vec![scope],
            include_superseded: true,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(listed.total, 2);

    // Guards.
    assert!(matches!(
        svc.supersede(old.id, old.id).await,
        Err(MemoryError::Invalid(_))
    ));
    assert!(matches!(
        svc.supersede(new.id, old.id).await,
        Err(MemoryError::Conflict(_))
    ));
    assert!(matches!(
        svc.supersede(old.id, aai_memory::MemoryId::new()).await,
        Err(MemoryError::NotFound(_))
    ));

    // Restore brings it back; purge removes superseded ones for good.
    svc.restore(old.id).await.unwrap();
    assert_eq!(
        svc.search(Query::new("authentication", [scope]))
            .await
            .unwrap()
            .hits
            .len(),
        2
    );
    svc.supersede(old.id, new.id).await.unwrap();
    assert_eq!(svc.purge_superseded(scope).await.unwrap(), 1);
    assert!(svc.get(old.id).await.unwrap().is_none());
}

#[tokio::test]
async fn expired_memories_are_hidden_then_deleted() {
    let (db, svc) = service().await;
    let scope = employee();
    let now = aai_core::now();
    let stale = create(
        &svc,
        note(
            scope,
            Kind::Fact,
            "The staging cluster is frozen for the release rehearsal.",
        )
        .expires_at(now - TimeDelta::hours(1)),
    )
    .await;
    let fresh = create(
        &svc,
        note(
            scope,
            Kind::Fact,
            "The staging cluster runs Kubernetes 1.31.",
        )
        .expires_at(now + TimeDelta::days(7)),
    )
    .await;

    let hits = svc
        .search(Query::new("staging cluster", [scope]))
        .await
        .unwrap();
    assert_eq!(
        hits.memories().map(|m| m.id).collect::<Vec<_>>(),
        vec![fresh.id]
    );
    let hits = svc
        .search(Query::new("staging cluster", [scope]).include_expired(true))
        .await
        .unwrap();
    assert_eq!(hits.hits.len(), 2);

    // An expired memory is not a dedupe target: the knowledge is stored afresh.
    create(
        &svc,
        note(
            scope,
            Kind::Fact,
            "The staging cluster is frozen for the release rehearsal.",
        ),
    )
    .await;

    assert_eq!(svc.expire_due(now).await.unwrap(), 1);
    assert!(svc.get(stale.id).await.unwrap().is_none());
    assert!(svc.get(fresh.id).await.unwrap().is_some());
    assert_eq!(svc.expire_due(now).await.unwrap(), 0);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM memories").await, 2);
    assert_eq!(svc.expire_due(now + TimeDelta::days(8)).await.unwrap(), 1);
}

#[tokio::test]
async fn forget_erases_row_index_vectors_and_history() {
    let (db, svc) = service().await;
    let scope = employee();
    let m = create(
        &svc,
        note(
            scope,
            Kind::Fact,
            "The customer Zebracorp negotiated a bespoke discount.",
        ),
    )
    .await;
    svc.update(
        m.id,
        MemoryPatch {
            content: Some("The customer Zebracorp negotiated a bespoke quarterly discount.".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let keep = create(
        &svc,
        note(
            scope,
            Kind::Fact,
            "Invoices are issued on the first business day.",
        ),
    )
    .await;

    assert_eq!(fts_matches(&db, "zebracorp").await, 1);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM memory_vectors").await, 2);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM memory_versions").await, 1);

    let shadow =
        "SELECT COUNT(*) FROM memories_fts_data WHERE instr(block, CAST('zebracorp' AS BLOB)) > 0";
    assert!(
        count(&db, shadow).await > 0,
        "the index physically holds the term before deletion"
    );

    assert!(svc.forget(m.id).await.unwrap());
    assert!(
        !svc.forget(m.id).await.unwrap(),
        "forgetting twice reports that nothing was there"
    );

    assert!(svc.get(m.id).await.unwrap().is_none());
    assert_eq!(fts_matches(&db, "zebracorp").await, 0);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM memories_fts").await, 1);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM memory_vectors").await, 1);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM memory_versions").await, 0);
    assert!(
        svc.search(Query::new("Zebracorp discount", [scope]))
            .await
            .unwrap()
            .hits
            .is_empty()
    );
    // The text is gone from the index's shadow tables too (secure-delete).
    assert_eq!(count(&db, shadow).await, 0);
    assert!(svc.get(keep.id).await.unwrap().is_some());

    // Forgetting a replacement makes what it superseded live again.
    let old = create(
        &svc,
        note(
            scope,
            Kind::Decision,
            "Releases are cut every second Tuesday.",
        ),
    )
    .await;
    let new = create(
        &svc,
        note(
            scope,
            Kind::Decision,
            "Releases are cut on demand from main.",
        ),
    )
    .await;
    svc.supersede(old.id, new.id).await.unwrap();
    svc.forget(new.id).await.unwrap();
    assert_eq!(svc.get(old.id).await.unwrap().unwrap().superseded_by, None);

    assert_eq!(svc.forget_scope(scope).await.unwrap(), 2);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM memories_fts").await, 0);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM memory_vectors").await, 0);
}

#[tokio::test]
async fn listing_pages_and_filters() {
    let (_db, svc) = service().await;
    let (a, b) = (project(), project());
    let topics = ["alpha", "bravo", "charlie", "delta", "echo"];
    for (i, t) in topics.iter().enumerate() {
        let kind = if i % 2 == 0 {
            Kind::Fact
        } else {
            Kind::Decision
        };
        create(
            &svc,
            note(
                a,
                kind,
                &format!("Subsystem {t} owns its own storage schema {i}."),
            )
            .tags(["storage", *t]),
        )
        .await;
    }
    create(
        &svc,
        note(b, Kind::Fact, "A different project keeps different notes."),
    )
    .await;

    let page = svc
        .list(ListFilter {
            scopes: vec![a],
            limit: 2,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!((page.total, page.items.len()), (5, 2));
    assert!(page.items[0].content.contains("echo"), "newest first");
    let page2 = svc
        .list(ListFilter {
            scopes: vec![a],
            limit: 2,
            offset: 4,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(page2.items.len(), 1);
    assert!(page2.items[0].content.contains("alpha"));

    let decisions = svc
        .list(ListFilter {
            scopes: vec![a],
            kinds: vec![Kind::Decision],
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(decisions.total, 2);
    let tagged = svc
        .list(ListFilter {
            tags: vec!["Storage".into(), "delta".into()],
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(tagged.total, 1);
    let everything = svc.list(ListFilter::default()).await.unwrap();
    assert_eq!(everything.total, 6);
    assert!(matches!(
        svc.list(ListFilter {
            limit: 0,
            ..Default::default()
        })
        .await,
        Err(MemoryError::Invalid(_))
    ));

    // Listing is inspection, not retrieval: it records no access.
    assert!(everything.items.iter().all(|m| m.access_count == 0));
    assert!(
        svc.list(ListFilter::default())
            .await
            .unwrap()
            .items
            .iter()
            .all(|m| m.access_count == 0)
    );
}

#[tokio::test]
async fn works_on_a_file_database_with_a_connection_pool() {
    let dir = tempfile::tempdir().unwrap();
    let db = aai_storage::Db::open(&dir.path().join("memory.db"))
        .await
        .unwrap();
    let svc = MemoryService::new(&db);
    let scope = employee();
    let mut new = note(
        scope,
        Kind::Skill,
        "Profile before optimising: use cargo flamegraph on the hot path.",
    );
    new.source = Source::document("notes/perf.md");
    let m = create(&svc, new).await;
    let (a, b) = tokio::join!(
        svc.search(Query::new("flamegraph profiling", [scope])),
        svc.remember(note(
            scope,
            Kind::Skill,
            "Use cargo nextest to run the test suite in parallel."
        ))
    );
    assert_eq!(a.unwrap().hits[0].memory.id, m.id);
    assert!(b.unwrap().is_created());
    assert!(svc.forget(m.id).await.unwrap());
    db.close().await;
}

#[tokio::test]
async fn keyset_pages_walk_the_whole_listing() {
    let (_db, svc) = service().await;
    for text in [
        "The billing service retries webhooks three times.",
        "Grafana dashboards live in the ops repository.",
        "Our staging cluster runs on two spare laptops.",
        "Invoices are numbered per calendar year.",
        "The founder prefers short weekly summaries.",
        "Backups rotate every Sunday at midnight.",
        "Customer emails go through a shared inbox.",
    ] {
        create(&svc, note(employee(), Kind::Fact, text)).await;
    }
    let all = svc
        .list(ListFilter {
            limit: 100,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(all.items.len(), 7);
    assert_eq!(all.next, None, "a short page is the last");

    let mut walked = Vec::new();
    let mut after = None;
    loop {
        let page = svc
            .list(ListFilter {
                limit: 3,
                after,
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(page.total, 7);
        walked.extend(page.items.iter().map(|m| m.id));
        match page.next {
            Some(next) => after = Some(next),
            None => break,
        }
    }
    assert_eq!(walked, all.items.iter().map(|m| m.id).collect::<Vec<_>>());
}
