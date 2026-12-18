//! Listing, paging and file-database behaviour.

use crate::{create, employee, note, project, service};
use aai_memory::{Kind, ListFilter, MemoryError, MemoryService, Query, Source};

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
