use crate::{count, create, employee, note, project, service};
use aai_memory::{
    EXPORT_FORMAT, EXPORT_VERSION, ExportDocument, Kind, ListFilter, MemoryError, MemoryPatch,
    Query, Source,
};
use chrono::TimeDelta;

#[tokio::test]
async fn export_import_round_trips_through_json() {
    let (_db, svc) = service().await;
    let (p, e, other) = (project(), employee(), project());

    let mut decision = note(
        p,
        Kind::Decision,
        "The public API is versioned in the URL path, starting at v1.",
    )
    .title("API versioning")
    .tags(["api", "versioning"])
    .importance(0.9)
    .confidence(0.95);
    decision.source = Source::document("adr/0007.md").with_quote("versioned in the URL path");
    let decision = create(&svc, decision).await;
    svc.update(
        decision.id,
        MemoryPatch {
            content: Some("The public API is versioned in the URL path, starting at v2.".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let old = create(
        &svc,
        note(
            p,
            Kind::Convention,
            "Errors are returned as plain text bodies.",
        ),
    )
    .await;
    let new = create(
        &svc,
        note(
            p,
            Kind::Convention,
            "Errors are returned as RFC 7807 problem documents.",
        ),
    )
    .await;
    svc.supersede(old.id, new.id).await.unwrap();
    create(
        &svc,
        note(
            e,
            Kind::Skill,
            "Use property tests for parsers and serializers.",
        )
        .expires_at(aai_core::now() + TimeDelta::days(90)),
    )
    .await;
    create(
        &svc,
        note(e, Kind::Fact, "A temporary note that has already lapsed.")
            .expires_at(aai_core::now() - TimeDelta::days(1)),
    )
    .await;
    create(
        &svc,
        note(
            other,
            Kind::Fact,
            "This belongs to a project that is not exported.",
        ),
    )
    .await;
    svc.search(Query::new("api versioning", [p])).await.unwrap();

    let doc = svc.export(&[p, e]).await.unwrap();
    assert_eq!(
        (doc.format.as_str(), doc.version),
        (EXPORT_FORMAT, EXPORT_VERSION)
    );
    assert_eq!(
        doc.memories.len(),
        5,
        "superseded and expired memories are exported; other scopes are not"
    );
    assert!(
        doc.memories
            .iter()
            .all(|m| m.memory.scope == p || m.memory.scope == e)
    );
    assert_eq!(
        doc.memories
            .iter()
            .find(|m| m.memory.id == decision.id)
            .unwrap()
            .history
            .len(),
        1
    );

    let json = serde_json::to_string_pretty(&doc).unwrap();
    let parsed: ExportDocument = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed, doc);

    // Into an empty database: everything arrives exactly as it left.
    let (db2, svc2) = service().await;
    let report = svc2.import(&parsed).await.unwrap();
    assert_eq!(
        (report.created, report.duplicates, report.skipped_existing),
        (5, 0, 0)
    );
    assert!(report.rejected.is_empty(), "{:?}", report.rejected);
    let back = svc2.export(&[p, e]).await.unwrap();
    assert_eq!(back.memories, doc.memories);
    assert_eq!(
        svc2.get(old.id).await.unwrap().unwrap().superseded_by,
        Some(new.id)
    );
    assert_eq!(svc2.history(decision.id).await.unwrap().len(), 1);

    // Imported memories are searchable by keyword and by vector.
    let hits = svc2
        .search(Query::new("api versioned url", [p]))
        .await
        .unwrap();
    assert_eq!(hits.hits[0].memory.id, decision.id);
    assert!(hits.hits[0].breakdown.cosine.is_some());
    assert_eq!(count(&db2, "SELECT COUNT(*) FROM memory_vectors").await, 5);
    let conventions = svc2
        .search(Query::new("errors returned", [p]))
        .await
        .unwrap();
    assert_eq!(
        conventions.memories().map(|m| m.id).collect::<Vec<_>>(),
        vec![new.id]
    );

    // Importing the same document again changes nothing.
    let report = svc2.import(&parsed).await.unwrap();
    assert_eq!(
        (report.created, report.duplicates, report.skipped_existing),
        (0, 0, 5)
    );
    assert_eq!(count(&db2, "SELECT COUNT(*) FROM memories").await, 5);

    // A full export covers every scope.
    assert_eq!(svc.export_all().await.unwrap().memories.len(), 6);
    assert!(matches!(
        svc.export(&[]).await,
        Err(MemoryError::Invalid(_))
    ));
}

#[tokio::test]
async fn import_deduplicates_against_existing_knowledge() {
    let (_db, source) = service().await;
    let p = project();
    let mut known = note(
        p,
        Kind::Convention,
        "Database migrations are forward only and never edited after merge.",
    )
    .importance(0.6);
    known.source = Source::document("CONTRIBUTING.md");
    create(&source, known).await;
    create(
        &source,
        note(
            p,
            Kind::Fact,
            "The staging database is refreshed from production every Sunday.",
        ),
    )
    .await;
    let doc = source.export(&[p]).await.unwrap();

    let (db, target) = service().await;
    let mut local = note(
        p,
        Kind::Convention,
        "database migrations are forward only, and never edited after merge",
    )
    .importance(0.4);
    local.source = Source::user("onboarding chat");
    let local = create(&target, local).await;

    let report = target.import(&doc).await.unwrap();
    assert_eq!(
        (report.created, report.duplicates, report.skipped_existing),
        (1, 1, 0)
    );
    assert_eq!(count(&db, "SELECT COUNT(*) FROM memories").await, 2);
    let merged = target.get(local.id).await.unwrap().unwrap();
    assert_eq!(
        merged.content, local.content,
        "imports never rewrite existing content"
    );
    assert_eq!(merged.version, 1);
    assert!(merged.importance > 0.6);
    let refs: Vec<&str> = merged.all_sources().map(|s| s.reference.as_str()).collect();
    assert_eq!(refs, vec!["onboarding chat", "CONTRIBUTING.md"]);
}

#[tokio::test]
async fn import_applies_the_storage_policy_and_checks_the_format() {
    let (_db, source) = service().await;
    let p = project();
    create(
        &source,
        note(
            p,
            Kind::Fact,
            "The build cache lives on the shared runner volume.",
        ),
    )
    .await;
    create(
        &source,
        note(
            p,
            Kind::Fact,
            "Release notes are generated from conventional commits.",
        ),
    )
    .await;
    create(
        &source,
        note(p, Kind::Fact, "Old approach: tag releases by hand."),
    )
    .await;
    let mut doc = source.export(&[p]).await.unwrap();
    // A tampered document: a credential, junk, an out-of-range weight and a dangling supersede link.
    doc.memories[0].memory.content =
        "The runner token is ghp_abcdefghijklmnopqrstuvwxyz0123456789".into();
    doc.memories[1].memory.importance = 7.0;
    doc.memories[2].memory.superseded_by = Some(aai_memory::MemoryId::new());
    let mut junk = doc.memories[1].clone();
    junk.memory.id = aai_memory::MemoryId::new();
    junk.memory.importance = 0.5;
    junk.memory.content = "ok".into();
    doc.memories.push(junk);
    let dup = doc.memories[0].clone();
    doc.memories.push(dup);

    let (db, target) = service().await;
    let report = target.import(&doc).await.unwrap();
    assert_eq!(report.created, 0);
    assert_eq!(report.rejected.len(), 5);
    let reasons: Vec<&str> = report.rejected.iter().map(|r| r.reason.as_str()).collect();
    assert!(
        reasons.iter().any(|r| r.contains("credential")),
        "{reasons:?}"
    );
    assert!(
        reasons.iter().any(|r| r.contains("importance")),
        "{reasons:?}"
    );
    assert!(reasons.iter().any(|r| r.contains("filler")), "{reasons:?}");
    assert!(
        reasons.iter().any(|r| r.contains("not available")),
        "{reasons:?}"
    );
    assert!(
        reasons.iter().any(|r| r.contains("duplicate id")),
        "{reasons:?}"
    );
    assert!(
        reasons.iter().all(|r| !r.contains("ghp_")),
        "rejection reasons never echo the secret"
    );
    assert_eq!(count(&db, "SELECT COUNT(*) FROM memories").await, 0);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM memories_fts").await, 0);
    assert_eq!(target.list(ListFilter::default()).await.unwrap().total, 0);

    let mut wrong = source.export(&[p]).await.unwrap();
    wrong.version = EXPORT_VERSION + 1;
    assert!(matches!(
        target.import(&wrong).await,
        Err(MemoryError::UnsupportedExport(_))
    ));
    wrong.version = EXPORT_VERSION;
    wrong.format = "something.else".into();
    assert!(matches!(
        target.import(&wrong).await,
        Err(MemoryError::UnsupportedExport(_))
    ));
}
