use crate::{count, create, employee, note, project, service};
use aai_memory::{
    DecayPolicy, Kind, MemoryError, MemoryResult, MemoryService, Query, Source, Summariser,
};
use async_trait::async_trait;
use chrono::TimeDelta;
use std::sync::Arc;

#[tokio::test]
async fn consolidation_merges_overlapping_memories_and_keeps_all_sources() {
    let (db, svc) = service().await;
    let scope = project();
    // Below the near-duplicate threshold of `remember`, above the consolidation one.
    let mut a = note(
        scope,
        Kind::KnownBug,
        "The search indexer crashes when a document exceeds the 10 MB limit.",
    )
    .importance(0.5)
    .tags(["search"]);
    a.source = Source::document("bugs/412.md");
    let mut b = note(
        scope,
        Kind::KnownBug,
        "The search indexer crashes when a document exceeds the 10 MB limit. Restarting the worker clears the stuck queue.",
    )
    .importance(0.8)
    .tags(["indexer"]);
    b.source = Source::url("https://tracker.example.org/412");
    let mut c = note(
        scope,
        Kind::KnownBug,
        "Search indexer crashes when document exceeds 10 MB limit, seen on tenant imports.",
    )
    .importance(0.3);
    c.source = Source::user("standup");
    let (a, b, c) = (
        create(&svc, a).await,
        create(&svc, b).await,
        create(&svc, c).await,
    );
    // Same topic but a different kind, and an unrelated bug: both must be left alone.
    let solution = create(
        &svc,
        note(
            scope,
            Kind::Solution,
            "The search indexer crashes when a document exceeds the 10 MB limit.",
        ),
    )
    .await;
    let unrelated = create(
        &svc,
        note(
            scope,
            Kind::KnownBug,
            "Avatar uploads fail silently for PNG files with transparency.",
        ),
    )
    .await;

    let report = svc.consolidate(scope).await.unwrap();
    assert_eq!(report.examined, 5);
    assert_eq!(report.clusters.len(), 1);
    let cluster = &report.clusters[0];
    assert_eq!(cluster.kept.id, b.id, "the most important member is kept");
    let mut absorbed = cluster.absorbed.clone();
    absorbed.sort();
    assert_eq!(absorbed, vec![a.id, c.id]);

    let kept = svc.get(b.id).await.unwrap().unwrap();
    assert_eq!(kept, cluster.kept);
    assert!(
        kept.content.starts_with(&b.content),
        "default summariser keeps the most important text verbatim"
    );
    assert!(
        kept.content.contains("tenant imports"),
        "distinct facts are appended: {}",
        kept.content
    );
    assert_eq!(
        kept.content.matches("10 MB limit").count(),
        2,
        "restated facts are not appended again"
    );
    let refs: Vec<&str> = kept.all_sources().map(|s| s.reference.as_str()).collect();
    assert_eq!(refs.len(), 3);
    for r in ["bugs/412.md", "https://tracker.example.org/412", "standup"] {
        assert!(refs.contains(&r), "source {r} lost");
    }
    assert_eq!(kept.tags, vec!["indexer".to_string(), "search".to_string()]);
    assert!((kept.importance - 0.8).abs() < 1e-6);
    assert_eq!(kept.version, 2);
    assert_eq!(svc.history(b.id).await.unwrap()[0].content, b.content);

    // Absorbed memories are superseded (auditable), not retrievable.
    for id in [a.id, c.id] {
        assert_eq!(
            svc.get(id).await.unwrap().unwrap().superseded_by,
            Some(b.id)
        );
    }
    let hits = svc
        .search(Query::new("search indexer crashes", [scope]).kinds([Kind::KnownBug]))
        .await
        .unwrap();
    assert_eq!(
        hits.memories().map(|m| m.id).collect::<Vec<_>>(),
        vec![b.id]
    );
    assert_eq!(
        svc.get(solution.id).await.unwrap().unwrap().superseded_by,
        None
    );
    assert_eq!(svc.get(unrelated.id).await.unwrap().unwrap().version, 1);

    // Idempotent: nothing left to merge.
    let again = svc.consolidate(scope).await.unwrap();
    assert!(again.clusters.is_empty());
    assert_eq!(again.examined, 3);
    assert_eq!(svc.purge_superseded(scope).await.unwrap(), 2);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM memories").await, 3);
}

struct BulletSummariser;

#[async_trait]
impl Summariser for BulletSummariser {
    async fn summarise(&self, texts: &[String]) -> MemoryResult<String> {
        Ok(format!(
            "SUMMARY of {} notes about connection pooling limits.",
            texts.len()
        ))
    }
}

struct EmptySummariser;

#[async_trait]
impl Summariser for EmptySummariser {
    async fn summarise(&self, _texts: &[String]) -> MemoryResult<String> {
        Ok("  ".into())
    }
}

#[tokio::test]
async fn consolidation_uses_the_application_summariser_and_validates_its_output() {
    let (db, _) = service().await;
    let scope = project();
    let plain = MemoryService::new(&db);
    create(
        &plain,
        note(
            scope,
            Kind::Fact,
            "The connection pool is capped at eight connections per process.",
        ),
    )
    .await;
    create(&plain, note(scope, Kind::Fact, "The connection pool is capped at eight connections per process; raise it via POOL_MAX.")).await;

    let broken = MemoryService::new(&db).with_summariser(Arc::new(EmptySummariser));
    assert!(matches!(
        broken.consolidate(scope).await,
        Err(MemoryError::Summarise(_))
    ));
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM memories WHERE superseded_by IS NOT NULL"
        )
        .await,
        0,
        "nothing merged on failure"
    );

    let modelled = MemoryService::new(&db).with_summariser(Arc::new(BulletSummariser));
    let report = modelled.consolidate(scope).await.unwrap();
    assert_eq!(report.absorbed_count(), 1);
    assert_eq!(
        report.clusters[0].kept.content,
        "SUMMARY of 2 notes about connection pooling limits."
    );
}

#[tokio::test]
async fn importance_decays_only_for_never_accessed_memories() {
    let (db, svc) = service().await;
    let scope = employee();
    let unused = create(
        &svc,
        note(
            scope,
            Kind::Research,
            "Benchmarks of three JSON parsers on large payloads.",
        )
        .importance(0.8),
    )
    .await;
    let used = create(
        &svc,
        note(
            scope,
            Kind::Research,
            "Survey of vector index libraries for embedded use.",
        )
        .importance(0.8),
    )
    .await;
    let instruction = create(
        &svc,
        note(
            scope,
            Kind::Instruction,
            "Always answer the founder in British English.",
        )
        .importance(0.8),
    )
    .await;
    svc.search(Query::new("vector index libraries", [scope]).limit(1))
        .await
        .unwrap();

    let policy = DecayPolicy {
        grace_days: 10.0,
        half_life_days: 30.0,
        floor: 0.1,
    };
    let created = unused.created_at;
    let importance = |id| {
        let svc = svc.clone();
        async move { svc.get(id).await.unwrap().unwrap().importance }
    };

    // Within the grace period nothing happens.
    assert_eq!(
        svc.decay_unused(created + TimeDelta::days(5), policy)
            .await
            .unwrap(),
        0
    );
    assert!((importance(unused.id).await - 0.8).abs() < 1e-6);

    // One half-life after the grace period: halved. Only the unused, non-instruction memory.
    assert_eq!(
        svc.decay_unused(created + TimeDelta::days(40), policy)
            .await
            .unwrap(),
        1
    );
    assert!((importance(unused.id).await - 0.4).abs() < 0.01);
    assert!((importance(used.id).await - 0.8).abs() < 1e-6);
    assert!((importance(instruction.id).await - 0.8).abs() < 1e-6);

    // Running again at the same instant changes nothing; decay composes over time.
    assert_eq!(
        svc.decay_unused(created + TimeDelta::days(40), policy)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        svc.decay_unused(created + TimeDelta::days(70), policy)
            .await
            .unwrap(),
        1
    );
    assert!((importance(unused.id).await - 0.2).abs() < 0.01);

    // Never below the floor.
    svc.decay_unused(created + TimeDelta::days(1000), policy)
        .await
        .unwrap();
    assert!((importance(unused.id).await - 0.1).abs() < 1e-6);
    assert_eq!(
        svc.decay_unused(created + TimeDelta::days(2000), policy)
            .await
            .unwrap(),
        0
    );

    assert!(matches!(
        svc.decay_unused(
            created,
            DecayPolicy {
                half_life_days: 0.0,
                ..policy
            }
        )
        .await,
        Err(MemoryError::Invalid(_))
    ));
    assert_eq!(count(&db, "SELECT COUNT(*) FROM memories").await, 3);
}

/// Decay reads its candidates in batches; a store larger than one batch is
/// still decayed in full, each memory once.
#[tokio::test]
async fn decay_covers_stores_larger_than_one_batch() {
    let (db, svc) = service().await;
    sqlx::query(
        "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 1199)
         INSERT INTO memories (id, scope_level, scope_id, kind, title, content, importance, confidence, source,
                               content_hash, created_at, updated_at)
         SELECT '00000000-0000-7000-8000-' || printf('%012d', i), 'employee', 'e1', 'fact', 'Title ' || i,
                'words ' || i, 0.8, 0.5, '{}', 'h' || i, '2026-01-01T00:00:00.000000Z', '2026-01-01T00:00:00.000000Z'
         FROM n",
    )
    .execute(db.pool())
    .await
    .unwrap();
    let policy = DecayPolicy {
        grace_days: 0.0,
        half_life_days: 30.0,
        floor: 0.1,
    };
    let at = chrono::DateTime::parse_from_rfc3339("2026-03-01T00:00:00Z")
        .unwrap()
        .with_timezone(&chrono::Utc);
    assert_eq!(svc.decay_unused(at, policy).await.unwrap(), 1200);
    let undecayed: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM memories WHERE decayed_at IS NULL")
            .fetch_one(db.pool())
            .await
            .unwrap();
    assert_eq!(undecayed, 0);
    // Applied once each: a second run at the same instant changes nothing.
    assert_eq!(svc.decay_unused(at, policy).await.unwrap(), 0);
}
