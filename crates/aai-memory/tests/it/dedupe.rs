use crate::{count, create, employee, fts_matches, note, project, service};
use aai_core::CoreError;
use aai_memory::{Kind, MemoryError, RejectReason, RememberOutcome, Source};

#[tokio::test]
async fn exact_duplicate_strengthens_instead_of_storing() {
    let (db, svc) = service().await;
    let scope = project();
    let first = create(
        &svc,
        note(
            scope,
            Kind::Convention,
            "All database access goes through the repository layer.",
        )
        .importance(0.4)
        .tags(["db"]),
    )
    .await;

    // Same words, different case, punctuation and spacing, and a different source.
    let mut again = note(
        scope,
        Kind::Convention,
        "all database access goes  through the REPOSITORY layer",
    )
    .importance(0.6)
    .tags(["Architecture"]);
    again.source =
        Source::document("docs/architecture.md").with_quote("goes through the repository layer");
    let outcome = svc.remember(again).await.unwrap();

    let RememberOutcome::Duplicate { existing } = outcome else {
        panic!("expected duplicate, got {outcome:?}")
    };
    assert_eq!(existing.id, first.id);
    assert!(
        (existing.importance - 0.65).abs() < 1e-6,
        "importance bumped above the max: {}",
        existing.importance
    );
    assert_eq!(existing.access_count, 1);
    assert!(existing.last_accessed_at.is_some());
    assert_eq!(
        existing.tags,
        vec!["architecture".to_string(), "db".to_string()]
    );
    assert_eq!(
        existing.additional_sources.len(),
        1,
        "the second source is preserved"
    );
    assert_eq!(
        existing.additional_sources[0].reference,
        "docs/architecture.md"
    );
    assert_eq!(
        existing.version, 1,
        "content did not change, so no new version"
    );
    assert_eq!(count(&db, "SELECT COUNT(*) FROM memories").await, 1);
    assert_eq!(svc.get(first.id).await.unwrap().unwrap(), existing);
}

#[tokio::test]
async fn near_duplicate_without_new_information_is_a_duplicate() {
    let (db, svc) = service().await;
    let scope = project();
    let first = create(
        &svc,
        note(
            scope,
            Kind::Fact,
            "The deploy pipeline runs integration tests before publishing artifacts.",
        ),
    )
    .await;
    let outcome = svc
        .remember(note(
            scope,
            Kind::Fact,
            "Before publishing artifacts the deploy pipeline runs the integration tests",
        ))
        .await
        .unwrap();
    let RememberOutcome::Duplicate { existing } = outcome else {
        panic!("expected duplicate, got {outcome:?}")
    };
    assert_eq!(existing.id, first.id);
    assert_eq!(existing.content, first.content);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM memories").await, 1);
}

#[tokio::test]
async fn near_duplicate_with_new_information_is_merged_and_versioned() {
    let (db, svc) = service().await;
    let scope = project();
    let base = "The nightly backup job copies the production database snapshot to cold storage at 02:00 UTC";
    let first = create(&svc, note(scope, Kind::Fact, base)).await;
    let mut extended = note(scope, Kind::Fact, &format!("{base} and verifies checksums"));
    extended.source = Source::url("https://wiki.example.org/backups");
    let outcome = svc.remember(extended).await.unwrap();

    let RememberOutcome::Merged { memory } = outcome else {
        panic!("expected merge, got {outcome:?}")
    };
    assert_eq!(memory.id, first.id);
    assert!(memory.content.starts_with(base));
    assert!(memory.content.contains("verifies checksums"));
    assert_eq!(memory.version, 2);
    assert_eq!(memory.all_sources().count(), 2);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM memories").await, 1);

    let history = svc.history(first.id).await.unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].content, base);
    assert_eq!(history[0].version, 1);
    assert_eq!(
        fts_matches(&db, "checksums").await,
        1,
        "keyword index follows the merge"
    );
}

#[tokio::test]
async fn merging_a_reworded_near_duplicate_loses_nothing() {
    let (_db, svc) = service().await;
    let scope = project();
    let common = "The ingest worker reads batches from the queue. It writes parquet files to object storage hourly. \
                  Metrics are exported to the monitoring stack every minute. Schema changes require a migration ticket.";
    let first = create(
        &svc,
        note(
            scope,
            Kind::Fact,
            &format!(
                "{common} Failed batches are parked in the quarantine bucket for manual review."
            ),
        ),
    )
    .await;
    let outcome = svc
        .remember(note(
            scope,
            Kind::Fact,
            &format!("{common} Failed batches are parked in the quarantine bucket and retried by the oncall engineer."),
        ))
        .await
        .unwrap();
    let RememberOutcome::Merged { memory } = outcome else {
        panic!("expected merge, got {outcome:?}")
    };
    assert_eq!(memory.id, first.id);
    assert!(
        memory.content.starts_with(&first.content),
        "existing text is kept"
    );
    assert!(memory.content.contains("manual review"));
    assert!(
        memory.content.contains("oncall engineer"),
        "the new detail is not dropped: {}",
        memory.content
    );
    assert_eq!(
        memory
            .content
            .matches("reads batches from the queue")
            .count(),
        1,
        "unchanged sentences are not repeated"
    );
    assert_eq!(svc.history(first.id).await.unwrap().len(), 1);
}

#[tokio::test]
async fn dedupe_is_confined_to_scope_and_kind() {
    let (db, svc) = service().await;
    let content = "Retry failed webhook deliveries three times with exponential backoff.";
    let (a, b) = (project(), project());
    create(&svc, note(a, Kind::Convention, content)).await;
    create(&svc, note(b, Kind::Convention, content)).await;
    create(&svc, note(a, Kind::Solution, content)).await;
    assert_eq!(count(&db, "SELECT COUNT(*) FROM memories").await, 3);
}

#[tokio::test]
async fn unrelated_memories_are_not_deduplicated() {
    let (db, svc) = service().await;
    let scope = employee();
    create(
        &svc,
        note(
            scope,
            Kind::Fact,
            "The billing service is written in Rust and uses SQLite.",
        ),
    )
    .await;
    create(
        &svc,
        note(
            scope,
            Kind::Fact,
            "The marketing site is a static bundle served from the CDN.",
        ),
    )
    .await;
    create(
        &svc,
        note(
            scope,
            Kind::Fact,
            "The billing service is deployed to three regions.",
        ),
    )
    .await;
    assert_eq!(count(&db, "SELECT COUNT(*) FROM memories").await, 3);
}

#[tokio::test]
async fn trivial_content_is_never_stored() {
    let (db, svc) = service().await;
    let scope = employee();
    for (content, expected) in [
        ("", RejectReason::Empty),
        ("   \n\t ", RejectReason::Empty),
        ("ok thanks!", RejectReason::Chatty),
        ("yes", RejectReason::Chatty),
        ("TODO", RejectReason::Trivial),
        ("!!! ??? ...", RejectReason::NoInformation),
    ] {
        match svc.remember(note(scope, Kind::Fact, content)).await {
            Err(MemoryError::Rejected(reason)) => assert_eq!(reason, expected, "{content:?}"),
            other => panic!("{content:?} should be rejected, got {other:?}"),
        }
    }
    let oversized = "lorem ipsum dolor ".repeat(2000);
    assert!(matches!(
        svc.remember(note(scope, Kind::Documentation, &oversized))
            .await,
        Err(MemoryError::Rejected(RejectReason::TooLarge { .. }))
    ));
    assert_eq!(count(&db, "SELECT COUNT(*) FROM memories").await, 0);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM memories_fts").await, 0);
}

#[tokio::test]
async fn credentials_never_enter_memory() {
    let (db, svc) = service().await;
    let scope = employee();
    let secrets = [
        "The staging key is sk-ant-api03-AbCdEf0123456789AbCdEf0123456789 so use that.",
        "Deploy with token ghp_abcdefghijklmnopqrstuvwxyz0123456789 from the CI settings.",
        "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAA\n-----END OPENSSH PRIVATE KEY-----",
        "Call the API with Authorization: Bearer 8f14e45fceea167a5a36dedd4bea2543 on every request.",
        "The admin panel password: Tr0ub4dor3xyz and the user is root.",
        "Connect to postgres://app:s3cretpw@db.internal:5432/prod for reporting.",
    ];
    for content in secrets {
        let r = svc.remember(note(scope, Kind::Fact, content)).await;
        assert!(
            matches!(
                r,
                Err(MemoryError::Rejected(RejectReason::ContainsSecret(_)))
            ),
            "{content}: {r:?}"
        );
    }
    // In the title, and in the provenance quote.
    let titled = note(
        scope,
        Kind::Fact,
        "The deploy token lives in the vault, not in the repository.",
    )
    .title("ghp_abcdefghijklmnopqrstuvwxyz0123456789");
    assert!(matches!(
        svc.remember(titled).await,
        Err(MemoryError::Rejected(RejectReason::ContainsSecret(_)))
    ));
    let mut quoted = note(
        scope,
        Kind::Fact,
        "The deploy token lives in the vault, not in the repository.",
    );
    quoted.source = Source::user("chat").with_quote("it's sk-proj-abcdEFGH1234ijklMNOP5678qrst");
    assert!(matches!(
        svc.remember(quoted).await,
        Err(MemoryError::Rejected(RejectReason::ContainsSecret(_)))
    ));

    assert_eq!(count(&db, "SELECT COUNT(*) FROM memories").await, 0);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM memories_fts").await, 0);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM memory_vectors").await, 0);

    // An edit cannot introduce one either.
    let ok = create(
        &svc,
        note(scope, Kind::Fact, "The deploy token lives in the vault."),
    )
    .await;
    let patch = aai_memory::MemoryPatch {
        content: Some("The deploy token is ghp_abcdefghijklmnopqrstuvwxyz0123456789".into()),
        ..Default::default()
    };
    assert!(matches!(
        svc.update(ok.id, patch).await,
        Err(MemoryError::Rejected(RejectReason::ContainsSecret(_)))
    ));
    assert_eq!(
        svc.get(ok.id).await.unwrap().unwrap().content,
        "The deploy token lives in the vault."
    );
}

#[tokio::test]
async fn invalid_input_is_reported_and_maps_to_core_errors() {
    let (_db, svc) = service().await;
    let scope = employee();
    let bad = note(
        scope,
        Kind::Fact,
        "Importance must be validated, not clamped.",
    )
    .importance(1.5);
    let err = svc.remember(bad).await.unwrap_err();
    assert!(matches!(err, MemoryError::Invalid(_)));
    assert_eq!(CoreError::from(err).code(), "invalid");

    let mut no_source = note(scope, Kind::Fact, "Every memory needs provenance.");
    no_source.source = Source::user("  ");
    assert!(matches!(
        svc.remember(no_source).await,
        Err(MemoryError::Invalid(_))
    ));

    let missing = aai_memory::MemoryId::new();
    let err = svc.history(missing).await.unwrap_err();
    assert_eq!(CoreError::from(err).code(), "not_found");
    let err = svc
        .remember(note(scope, Kind::Fact, "ok"))
        .await
        .unwrap_err();
    assert_eq!(CoreError::from(err).code(), "invalid");
}

#[tokio::test]
async fn title_is_derived_when_missing() {
    let (_db, svc) = service().await;
    let m = create(
        &svc,
        note(
            employee(),
            Kind::Fact,
            "First line is the title.\nSecond line has details.",
        ),
    )
    .await;
    assert_eq!(m.title, "First line is the title.");
    let m = create(
        &svc,
        note(employee(), Kind::Fact, "Explicit titles are kept as given.").title("  My title "),
    )
    .await;
    assert_eq!(m.title, "My title");
}
