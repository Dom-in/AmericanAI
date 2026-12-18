mod common;

use aai_digest::{BadgeOptions, Count, DigestReader, OWNER};
use common::*;

#[tokio::test]
async fn nothing_waiting_gives_zero_badges() {
    let db = db().await;
    let b = DigestReader::new(&db)
        .badges(OWNER, &BadgeOptions::default())
        .await
        .unwrap();
    assert_eq!(b.waiting_on_you, Count::default());
    assert_eq!(b.unread_notifications, Count::default());
    assert!(b.by_company.is_empty());
    assert!(b.by_employee.is_empty());
    assert!(!b.capped);
}

#[tokio::test]
async fn waiting_items_are_counted_per_company_and_employee() {
    let db = db().await;
    approval(&db, "a1", "low", "c1", "e1", &at("01:00"), "pending").await;
    approval(&db, "a2", "high", "c1", "e1", &at("02:00"), "pending").await;
    approval(&db, "a3", "high", "c2", "e2", &at("02:00"), "rejected").await;
    task(&db, "t1", "c2", Some("e2"), "reviewing", &at("01:00")).await;
    task(&db, "t2", "c2", None, "reviewing", &at("01:00")).await;
    // Failures are not "waiting on you".
    task(&db, "t3", "c1", Some("e1"), "failed", &at("01:00")).await;
    plan(&db, "p1", "c1", "awaiting_approval", &at("01:00")).await;
    proposal(&db, "pr1", "open", &at("01:00")).await;
    inbox(
        &db,
        "1",
        "c2",
        "employee:e2",
        OWNER,
        "mention",
        &at("01:00"),
        false,
    )
    .await;
    inbox(
        &db,
        "2",
        "c2",
        "employee:e2",
        OWNER,
        "mention",
        &at("01:00"),
        true,
    )
    .await;
    inbox(
        &db,
        "3",
        "c2",
        "employee:e2",
        "employee:e1",
        "mention",
        &at("01:00"),
        false,
    )
    .await;
    notification(&db, "n1", 1, Some("c2"), None, &at("01:00"), false, false).await;
    notification(&db, "n2", 1, None, None, &at("01:00"), false, false).await;
    notification(&db, "n3", 1, Some("c2"), None, &at("01:00"), true, false).await;

    let b = DigestReader::new(&db)
        .badges(OWNER, &BadgeOptions::default())
        .await
        .unwrap();
    // 2 approvals + 2 reviews + 1 plan + 1 proposal + 1 inbox.
    assert_eq!(b.waiting_on_you.count, 7);
    assert_eq!(b.unread_notifications.count, 2);
    assert_eq!(b.unhandled_inbox.count, 1);
    assert!(!b.capped);

    let company = |id: Option<&str>| {
        b.by_company
            .iter()
            .find(|c| c.company.as_ref().map(|c| c.id.as_str()) == id)
            .unwrap_or_else(|| panic!("no badge for {id:?}: {:#?}", b.by_company))
    };
    let acme = company(Some("c1"));
    assert_eq!(acme.company.as_ref().unwrap().name.as_deref(), Some("Acme"));
    assert_eq!((acme.waiting_on_you, acme.unread_notifications), (3, 0));
    let beta = company(Some("c2"));
    assert_eq!((beta.waiting_on_you, beta.unread_notifications), (3, 1));
    // The proposal and the company-less notification.
    let none = company(None);
    assert_eq!((none.waiting_on_you, none.unread_notifications), (1, 1));

    let emp: Vec<(&str, Option<&str>, Option<&str>, u64)> = b
        .by_employee
        .iter()
        .map(|e| {
            (
                e.employee.id.as_str(),
                e.employee.name.as_deref(),
                e.company_id.as_deref(),
                e.waiting_on_you,
            )
        })
        .collect();
    assert_eq!(
        emp,
        vec![
            ("e1", Some("Ada"), Some("c1"), 2),
            ("e2", Some("Bo"), Some("c2"), 2),
        ]
    );
}

#[tokio::test]
async fn a_source_that_reaches_its_cap_is_marked_capped() {
    let db = db().await;
    for i in 0..3 {
        approval(
            &db,
            &format!("a{i}"),
            "low",
            "c1",
            "e1",
            &at("01:00"),
            "pending",
        )
        .await;
    }
    task(&db, "t1", "c1", None, "reviewing", &at("01:00")).await;
    let reader = DigestReader::new(&db);
    let b = reader
        .badges(OWNER, &BadgeOptions { cap: 2 })
        .await
        .unwrap();
    assert_eq!(
        b.waiting_on_you,
        Count {
            count: 3,
            capped: true
        }
    );
    assert!(b.capped);
    let b = reader
        .badges(OWNER, &BadgeOptions { cap: 10 })
        .await
        .unwrap();
    assert_eq!(
        b.waiting_on_you,
        Count {
            count: 4,
            capped: false
        }
    );
    assert_eq!(
        reader
            .waiting_on_you(OWNER, &BadgeOptions { cap: 10 })
            .await
            .unwrap()
            .count,
        4
    );
}
