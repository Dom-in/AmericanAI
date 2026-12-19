mod common;

use aai_digest::{
    DigestError, DigestReader, FailureSource, OWNER, Pricing, ReviewVerdict, Screen, TodayOptions,
};
use chrono::NaiveDate;
use common::*;

fn dec18() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, 18).unwrap()
}

#[tokio::test]
async fn a_quiet_day_reports_nothing_and_no_usage() {
    let db = db().await;
    let d = DigestReader::new(&db)
        .today(OWNER, dec18(), 0, &TodayOptions::default())
        .await
        .unwrap();
    assert_eq!(d.completed.count.count, 0);
    assert!(d.completed.items.is_empty());
    assert_eq!(d.failures.count.count, 0);
    assert_eq!(d.spend.pricing, Pricing::NoUsage);
    assert_eq!(d.spend.cost_usd, None);
    assert_eq!(d.spend.label, "no usage recorded");
    assert!(d.spend_by_company.is_empty());
    assert_eq!(d.needs_you.count, 0);
}

#[tokio::test]
async fn the_day_is_cut_at_the_owners_offset() {
    let db = db().await;
    // 23:30 UTC on the 17th is 00:30 on the 18th at UTC+1.
    task(
        &db,
        "t-late",
        "c1",
        Some("e1"),
        "completed",
        "2026-12-17T23:30:00.000000Z",
    )
    .await;
    // 23:30 UTC on the 18th is the 19th at UTC+1.
    task(&db, "t-next", "c1", Some("e1"), "completed", &at("23:30")).await;
    task(&db, "t-noon", "c2", None, "completed", &at("12:00")).await;
    let reader = DigestReader::new(&db);

    let plus1 = reader
        .today(OWNER, dec18(), 60, &TodayOptions::default())
        .await
        .unwrap();
    let ids: Vec<&str> = plus1
        .completed
        .items
        .iter()
        .map(|t| t.task_id.as_str())
        .collect();
    assert_eq!(ids, vec!["t-noon", "t-late"]);
    assert_eq!(plus1.start.to_rfc3339(), "2026-12-17T23:00:00+00:00");

    let utc = reader
        .today(OWNER, dec18(), 0, &TodayOptions::default())
        .await
        .unwrap();
    let ids: Vec<&str> = utc
        .completed
        .items
        .iter()
        .map(|t| t.task_id.as_str())
        .collect();
    assert_eq!(ids, vec!["t-next", "t-noon"]);
    let first = &utc.completed.items[0];
    assert_eq!(
        first.company.as_ref().unwrap().name.as_deref(),
        Some("Acme")
    );
    assert_eq!(
        first.employee.as_ref().unwrap().name.as_deref(),
        Some("Ada")
    );
    assert_eq!(first.link.screen, Screen::Task);

    let err = reader
        .today(OWNER, dec18(), 24 * 60, &TodayOptions::default())
        .await
        .unwrap_err();
    assert!(matches!(err, DigestError::Invalid(_)));
}

#[tokio::test]
async fn started_and_blocked_count_each_task_once() {
    let db = db().await;
    task(&db, "t1", "c1", Some("e1"), "in_progress", &at("10:00")).await;
    task(&db, "t2", "c1", Some("e1"), "blocked", &at("11:00")).await;
    history(
        &db,
        "t1",
        "c1",
        "assigned",
        "in_progress",
        &at("08:00"),
        SYSTEM_ACTOR,
    )
    .await;
    history(
        &db,
        "t1",
        "c1",
        "waiting",
        "in_progress",
        &at("10:00"),
        SYSTEM_ACTOR,
    )
    .await;
    history(
        &db,
        "t2",
        "c1",
        "assigned",
        "in_progress",
        &at("09:00"),
        SYSTEM_ACTOR,
    )
    .await;
    history(
        &db,
        "t2",
        "c1",
        "in_progress",
        "blocked",
        &at("11:00"),
        SYSTEM_ACTOR,
    )
    .await;
    // Yesterday: not today.
    history(
        &db,
        "t2",
        "c1",
        "ready",
        "in_progress",
        "2026-12-17T09:00:00.000000Z",
        SYSTEM_ACTOR,
    )
    .await;

    let d = DigestReader::new(&db)
        .today(OWNER, dec18(), 0, &TodayOptions::default())
        .await
        .unwrap();
    assert_eq!(d.started.count.count, 2);
    let started: Vec<(&str, String)> = d
        .started
        .items
        .iter()
        .map(|t| (t.task_id.as_str(), t.at.format("%H:%M").to_string()))
        .collect();
    assert_eq!(
        started,
        vec![("t1", "10:00".into()), ("t2", "09:00".into())]
    );
    assert_eq!(d.blocked.count.count, 1);
    assert_eq!(d.blocked.items[0].title.as_deref(), Some("Task t2"));
}

#[tokio::test]
async fn only_the_owners_review_decisions_are_counted() {
    let db = db().await;
    task(&db, "t1", "c1", Some("e1"), "completed", &at("09:00")).await;
    task(&db, "t2", "c2", Some("e2"), "in_progress", &at("10:00")).await;
    task(&db, "t3", "c2", Some("e2"), "completed", &at("11:00")).await;
    history(
        &db,
        "t1",
        "c1",
        "reviewing",
        "completed",
        &at("09:00"),
        OWNER_ACTOR,
    )
    .await;
    history(
        &db,
        "t2",
        "c2",
        "reviewing",
        "in_progress",
        &at("10:00"),
        OWNER_ACTOR,
    )
    .await;
    // Completed by the system straight from testing: not an owner review.
    history(
        &db,
        "t3",
        "c2",
        "testing",
        "completed",
        &at("11:00"),
        SYSTEM_ACTOR,
    )
    .await;
    // Not a review: an ordinary start.
    history(
        &db,
        "t2",
        "c2",
        "assigned",
        "in_progress",
        &at("08:00"),
        OWNER_ACTOR,
    )
    .await;

    let d = DigestReader::new(&db)
        .today(OWNER, dec18(), 0, &TodayOptions::default())
        .await
        .unwrap();
    assert_eq!(d.reviews_decided.count.count, 2);
    let got: Vec<(&str, ReviewVerdict)> = d
        .reviews_decided
        .items
        .iter()
        .map(|r| (r.task.task_id.as_str(), r.verdict))
        .collect();
    assert_eq!(
        got,
        vec![
            ("t2", ReviewVerdict::SentBack),
            ("t1", ReviewVerdict::Accepted)
        ]
    );
    assert_eq!(
        d.reviews_decided.items[0].reason.as_deref(),
        Some("reviewing -> in_progress")
    );
}

#[tokio::test]
async fn failures_merge_tasks_and_runs_newest_first() {
    let db = db().await;
    task(&db, "t1", "c1", Some("e1"), "failed", &at("09:00")).await;
    history(
        &db,
        "t1",
        "c1",
        "in_progress",
        "failed",
        &at("09:00"),
        SYSTEM_ACTOR,
    )
    .await;
    run(
        &db,
        "r1",
        "e2",
        "c2",
        None,
        "failed",
        &at("10:00"),
        &at("10:30"),
    )
    .await;
    run(
        &db,
        "r-old",
        "e2",
        "c2",
        None,
        "failed",
        "2026-12-17T10:00:00.000000Z",
        "2026-12-17T10:30:00.000000Z",
    )
    .await;

    let d = DigestReader::new(&db)
        .today(OWNER, dec18(), 0, &TodayOptions::default())
        .await
        .unwrap();
    assert_eq!(d.failures.count.count, 2);
    let f: Vec<(FailureSource, &str, Option<&str>)> = d
        .failures
        .items
        .iter()
        .map(|f| (f.source, f.link.id.as_str(), f.detail.as_deref()))
        .collect();
    assert_eq!(
        f,
        vec![
            (FailureSource::Run, "r1", Some("model refused")),
            (FailureSource::Task, "t1", Some("in_progress -> failed")),
        ]
    );
}

#[tokio::test]
async fn spend_is_the_sum_of_recorded_costs_and_unpriced_calls_are_named() {
    let db = db().await;
    usage(&db, "u1", &at("09:00"), Some("e1"), Some(0.5), true).await;
    usage(&db, "u2", &at("10:00"), Some("e1"), Some(0.25), false).await;
    usage(&db, "u3", &at("11:00"), Some("e2"), None, true).await;
    usage(&db, "u4", &at("12:00"), None, None, true).await;
    usage(
        &db,
        "u-yesterday",
        "2026-12-17T12:00:00.000000Z",
        Some("e1"),
        Some(9.0),
        true,
    )
    .await;

    let d = DigestReader::new(&db)
        .today(OWNER, dec18(), 0, &TodayOptions::default())
        .await
        .unwrap();
    let s = &d.spend;
    assert_eq!(s.calls.count, 4);
    assert_eq!(
        (s.priced_calls, s.unpriced_calls, s.failed_calls),
        (2, 2, 1)
    );
    assert_eq!(s.cost_usd, Some(0.75));
    assert_eq!(s.pricing, Pricing::PartlyPriced);
    assert_eq!(s.label, "$0.75 + 2 unpriced calls");
    assert_eq!(s.input_tokens, Some(400));

    let by: Vec<(Option<&str>, Pricing, Option<f64>)> = d
        .spend_by_company
        .iter()
        .map(|c| {
            (
                c.company.as_ref().map(|c| c.id.as_str()),
                c.spend.pricing,
                c.spend.cost_usd,
            )
        })
        .collect();
    assert_eq!(
        by,
        vec![
            (Some("c1"), Pricing::Priced, Some(0.75)),
            (None, Pricing::Unpriced, None),
            (Some("c2"), Pricing::Unpriced, None),
        ]
    );
    assert_eq!(d.spend_by_company[2].spend.label, "unpriced (1 call)");
}

#[tokio::test]
async fn capped_sections_and_spend_say_so() {
    let db = db().await;
    for i in 0..4 {
        task(
            &db,
            &format!("t{i}"),
            "c1",
            None,
            "completed",
            &at(&format!("0{i}:00")),
        )
        .await;
        usage(&db, &format!("u{i}"), &at("09:00"), None, Some(1.0), true).await;
    }
    approval(&db, "a1", "low", "c1", "e1", &at("01:00"), "pending").await;
    let opts = TodayOptions {
        list_limit: 1,
        cap: 3,
        spend_cap: 2,
        ..TodayOptions::default()
    };
    let d = DigestReader::new(&db)
        .today(OWNER, dec18(), 0, &opts)
        .await
        .unwrap();
    assert_eq!(d.completed.count.count, 3);
    assert!(d.completed.count.capped);
    assert_eq!(d.completed.items.len(), 1);
    assert_eq!(d.completed.items[0].task_id, "t3");
    assert!(d.spend.calls.capped);
    assert_eq!(d.spend.label, "$2.00 (first 2 calls only)");
    assert_eq!(d.needs_you.count, 1);
}
