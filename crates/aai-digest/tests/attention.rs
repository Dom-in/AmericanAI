mod common;

use aai_digest::{
    AttentionItem, AttentionKind, AttentionOptions, DigestError, DigestReader, OWNER, Screen,
    Urgency,
};
use chrono::{DateTime, Utc};
use common::*;

fn now() -> DateTime<Utc> {
    "2026-12-18T12:00:00Z".parse().unwrap()
}

async fn attention(db: &aai_storage::Db) -> Vec<AttentionItem> {
    DigestReader::new(db)
        .needs_attention(OWNER, now(), &AttentionOptions::default())
        .await
        .unwrap()
}

fn kinds(items: &[AttentionItem]) -> Vec<AttentionKind> {
    items.iter().map(|i| i.kind).collect()
}

#[tokio::test]
async fn an_empty_workspace_needs_nothing() {
    let db = db().await;
    assert!(attention(&db).await.is_empty());
}

#[tokio::test]
async fn items_are_ranked_by_the_documented_rule() {
    let db = db().await;
    // Info: a plain unread notification, oldest of all.
    notification(
        &db,
        "n-info",
        1,
        Some("c1"),
        None,
        &at("01:00"),
        false,
        false,
    )
    .await;
    // Message: a mention in the owner's inbox.
    inbox(
        &db,
        "1",
        "c1",
        "employee:e1",
        "owner",
        "mention",
        &at("02:00"),
        false,
    )
    .await;
    // Broken: a blocked task and a failed run.
    task(&db, "tb", "c1", Some("e1"), "blocked", &at("03:00")).await;
    run(
        &db,
        "rf",
        "e2",
        "c2",
        None,
        "failed",
        &at("03:00"),
        &at("04:00"),
    )
    .await;
    // Review.
    task(&db, "tr", "c2", Some("e2"), "reviewing", &at("05:00")).await;
    // Decide: a low-risk approval (older) and a critical one (newer).
    approval(&db, "a-low", "low", "c1", "e1", &at("06:00"), "pending").await;
    approval(
        &db,
        "a-crit",
        "critical",
        "c2",
        "e2",
        &at("07:00"),
        "pending",
    )
    .await;

    let items = attention(&db).await;
    let order: Vec<(Urgency, &str)> = items
        .iter()
        .map(|i| (i.urgency, i.link.id.as_str()))
        .collect();
    assert_eq!(
        order,
        vec![
            (Urgency::Decide, "a-crit"),
            (Urgency::Decide, "a-low"),
            (Urgency::Review, "tr"),
            (Urgency::Broken, "tb"),
            (Urgency::Broken, "rf"),
            (Urgency::Message, "ch-c1"),
            (Urgency::Info, "n-info"),
        ]
    );
    let crit = &items[0];
    assert_eq!(crit.kind, AttentionKind::ToolApproval);
    assert_eq!(crit.severity, 3);
    assert_eq!(crit.company.as_ref().unwrap().name.as_deref(), Some("Beta"));
    assert_eq!(crit.employee.as_ref().unwrap().name.as_deref(), Some("Bo"));
    assert_eq!(crit.link.screen, Screen::Reviews);
    assert_eq!(crit.link.route.as_deref(), Some("/reviews"));
    assert_eq!(crit.since, at("07:00").parse::<DateTime<Utc>>().unwrap());
}

#[tokio::test]
async fn decided_read_and_handled_things_are_not_listed() {
    let db = db().await;
    approval(&db, "a1", "high", "c1", "e1", &at("01:00"), "approved").await;
    notification(&db, "n-read", 2, None, None, &at("01:00"), true, false).await;
    notification(&db, "n-dismissed", 2, None, None, &at("01:00"), false, true).await;
    inbox(
        &db,
        "1",
        "c1",
        "employee:e1",
        "owner",
        "mention",
        &at("01:00"),
        true,
    )
    .await;
    inbox(
        &db,
        "2",
        "c1",
        "owner",
        "employee:e1",
        "mention",
        &at("01:00"),
        false,
    )
    .await;
    plan(&db, "p-done", "c1", "applied", &at("01:00")).await;
    proposal(&db, "pr-done", "confirmed", &at("01:00")).await;
    task(&db, "t-ok", "c1", None, "in_progress", &at("01:00")).await;
    assert!(attention(&db).await.is_empty());
}

#[tokio::test]
async fn plans_proposals_and_inbox_requests_carry_their_links() {
    let db = db().await;
    plan(&db, "p1", "c1", "needs_answers", &at("01:00")).await;
    proposal(&db, "pr1", "open", &at("02:00")).await;
    inbox(
        &db,
        "9",
        "c2",
        "employee:e2",
        "owner",
        "escalation",
        &at("03:00"),
        false,
    )
    .await;

    let items = attention(&db).await;
    assert_eq!(
        kinds(&items),
        vec![
            AttentionKind::InboxMessage,
            AttentionKind::PlanDecision,
            AttentionKind::AssistantProposal
        ]
    );
    let esc = &items[0];
    assert_eq!((esc.urgency, esc.severity), (Urgency::Decide, 3));
    assert_eq!(esc.title, "Question 9");
    assert_eq!(esc.detail.as_deref(), Some("escalation in team-c2"));
    assert_eq!(esc.employee.as_ref().unwrap().id, "e2");
    assert_eq!(esc.link.screen, Screen::Channel);
    assert_eq!(esc.link.route, None);
    assert_eq!(items[1].link.route.as_deref(), Some("/planning/p1"));
    assert_eq!(
        items[1].detail.as_deref(),
        Some("The plan has questions for you")
    );
    assert_eq!(items[2].link.screen, Screen::Assistant);
    assert_eq!(items[2].link.id, "conv");
    assert_eq!(items[2].urgency, Urgency::Message);
}

#[tokio::test]
async fn failed_runs_are_listed_only_while_they_still_matter() {
    let db = db().await;
    // Listed: failed an hour ago, task still failed.
    task(&db, "t1", "c1", Some("e1"), "failed", &at("11:00")).await;
    run(
        &db,
        "r-recent",
        "e1",
        "c1",
        Some("t1"),
        "failed",
        &at("10:00"),
        &at("11:00"),
    )
    .await;
    // Not listed: outside the 24 h window.
    run(
        &db,
        "r-old",
        "e1",
        "c1",
        None,
        "failed",
        "2026-12-16T10:00:00.000000Z",
        "2026-12-16T11:00:00.000000Z",
    )
    .await;
    // Not listed: a later run of the same task exists.
    task(&db, "t2", "c1", Some("e1"), "in_progress", &at("09:00")).await;
    run(
        &db,
        "r-superseded",
        "e1",
        "c1",
        Some("t2"),
        "failed",
        &at("08:00"),
        &at("09:00"),
    )
    .await;
    run(
        &db,
        "r-retry",
        "e1",
        "c1",
        Some("t2"),
        "working",
        &at("11:50"),
        &at("11:55"),
    )
    .await;
    // Not listed: its task has since been completed.
    task(&db, "t3", "c1", Some("e1"), "completed", &at("10:30")).await;
    run(
        &db,
        "r-fixed",
        "e1",
        "c1",
        Some("t3"),
        "failed",
        &at("09:00"),
        &at("10:00"),
    )
    .await;

    let items = attention(&db).await;
    let runs: Vec<&str> = items
        .iter()
        .filter(|i| i.kind == AttentionKind::RunFailed)
        .map(|i| i.link.id.as_str())
        .collect();
    assert_eq!(runs, vec!["r-recent"]);
    let run = items.iter().find(|i| i.link.id == "r-recent").unwrap();
    assert_eq!(run.detail.as_deref(), Some("model refused"));
    assert_eq!(run.link.route.as_deref(), Some("/agents/r-recent"));
    assert!(
        items
            .iter()
            .any(|i| i.kind == AttentionKind::TaskFailed && i.link.id == "t1")
    );
}

#[tokio::test]
async fn a_working_run_without_a_checkpoint_for_too_long_is_stalled() {
    let db = db().await;
    run(
        &db,
        "r-stalled",
        "e1",
        "c1",
        None,
        "coding",
        &at("09:00"),
        &at("10:00"),
    )
    .await;
    run(
        &db,
        "r-fresh",
        "e1",
        "c1",
        None,
        "coding",
        &at("11:00"),
        &at("11:45"),
    )
    .await;
    run(
        &db,
        "r-starved",
        "e2",
        "c2",
        None,
        "waiting_for_resources",
        &at("11:00"),
        &at("11:59"),
    )
    .await;
    let items = attention(&db).await;
    let got: Vec<(AttentionKind, &str)> =
        items.iter().map(|i| (i.kind, i.link.id.as_str())).collect();
    assert_eq!(
        got,
        vec![
            (AttentionKind::RunStalled, "r-stalled"),
            (AttentionKind::RunWaitingForResources, "r-starved"),
        ]
    );
}

#[tokio::test]
async fn notifications_link_to_their_task_and_critical_ones_rank_as_broken() {
    let db = db().await;
    notification(
        &db,
        "n-task",
        3,
        Some("c1"),
        Some("t9"),
        &at("01:00"),
        false,
        false,
    )
    .await;
    notification(&db, "n-plain", 0, None, None, &at("02:00"), false, false).await;
    let items = attention(&db).await;
    assert_eq!(items[0].link.screen, Screen::Task);
    assert_eq!(items[0].link.id, "t9");
    assert_eq!(items[0].urgency, Urgency::Broken);
    assert_eq!(items[1].link.screen, Screen::Notifications);
    assert_eq!(items[1].link.id, "n-plain");
    assert_eq!(items[1].company, None);
}

#[tokio::test]
async fn task_reasons_are_read_from_their_json_and_bad_json_is_left_out() {
    let db = db().await;
    task(&db, "tb1", "c1", None, "blocked", &at("01:00")).await;
    status_reason(
        &db,
        "tb1",
        r#"{"source":"dependency","message":"Waiting on the API key"}"#,
    )
    .await;
    task(&db, "tb2", "c1", None, "blocked", &at("02:00")).await;
    status_reason(&db, "tb2", "not json").await;
    let items = attention(&db).await;
    assert_eq!(items[0].detail.as_deref(), Some("Waiting on the API key"));
    assert_eq!(items[0].employee, None);
    assert_eq!(items[1].detail, None);
}

#[tokio::test]
async fn a_deleted_employee_keeps_its_id_without_a_name() {
    let db = db().await;
    approval(&db, "a1", "medium", "c1", "gone", &at("01:00"), "pending").await;
    let items = attention(&db).await;
    let e = items[0].employee.as_ref().unwrap();
    assert_eq!((e.id.as_str(), e.name.as_deref()), ("gone", None));
}

#[tokio::test]
async fn limits_bound_each_source_and_the_result() {
    let db = db().await;
    for i in 0..5 {
        approval(
            &db,
            &format!("a{i}"),
            "low",
            "c1",
            "e1",
            &at(&format!("0{i}:00")),
            "pending",
        )
        .await;
        task(&db, &format!("t{i}"), "c1", None, "reviewing", &at("01:00")).await;
    }
    let reader = DigestReader::new(&db);
    let opts = AttentionOptions {
        per_kind_limit: 2,
        max_items: 3,
        ..AttentionOptions::default()
    };
    let items = reader.needs_attention(OWNER, now(), &opts).await.unwrap();
    assert_eq!(
        kinds(&items),
        vec![
            AttentionKind::ToolApproval,
            AttentionKind::ToolApproval,
            AttentionKind::Review
        ]
    );
    // Oldest approvals come first.
    assert_eq!(items[0].link.id, "a0");
}

#[tokio::test]
async fn corrupt_rows_are_errors_not_gaps() {
    let db = db().await;
    approval(&db, "a1", "low", "c1", "e1", "yesterday", "pending").await;
    let err = DigestReader::new(&db)
        .needs_attention(OWNER, now(), &AttentionOptions::default())
        .await
        .unwrap_err();
    assert!(matches!(err, DigestError::Corrupt(_)), "{err}");

    let db = common::db().await;
    approval(
        &db,
        "a1",
        "apocalyptic",
        "c1",
        "e1",
        &at("01:00"),
        "pending",
    )
    .await;
    let err = DigestReader::new(&db)
        .needs_attention(OWNER, now(), &AttentionOptions::default())
        .await
        .unwrap_err();
    assert!(err.to_string().contains("apocalyptic"), "{err}");
}

#[tokio::test]
async fn a_held_automation_waits_on_the_owner_until_it_is_decided() {
    let db = db().await;
    let held = "waiting_approval";
    automation_run(&db, "g1", Some("c1"), held, "Publish it?", &at("02:00")).await;
    automation_run(&db, "g2", None, held, "Send it?", &at("01:00")).await;
    automation_run(&db, "g3", Some("c1"), "cancelled", "Old", &at("01:00")).await;

    let items = attention(&db).await;
    assert_eq!(items.len(), 2, "decided runs do not wait");
    assert_eq!(items[0].link.id, "g2", "waiting longest first");
    assert!(items[0].company.is_none());
    let item = &items[1];
    assert_eq!(
        (item.kind, item.urgency),
        (AttentionKind::AutomationApproval, Urgency::Decide)
    );
    assert_eq!(item.title, "Weekly post");
    assert_eq!(item.detail.as_deref(), Some("Publish it?"));
    assert_eq!(item.company.as_ref().unwrap().id, "c1");
    assert_eq!(item.link.route.as_deref(), Some("/automations"));

    let waiting = DigestReader::new(&db)
        .waiting_on_you(OWNER, &aai_digest::BadgeOptions::default())
        .await
        .unwrap();
    assert_eq!(waiting.count, 2);
}

#[tokio::test]
async fn an_open_question_is_a_decision_and_counts_once() {
    let db = db().await;
    question(&db, "q1", "c1", "e1", &at("01:00"), "open").await;
    question(&db, "q2", "c1", "e1", &at("02:00"), "answered").await;
    // Nobody would read an answer to this one: its run has ended.
    question(&db, "q3", "c1", "e1", &at("03:00"), "open").await;
    aai_storage::sqlx::query("UPDATE agent_runs SET status = 'failed', updated_at = '2026-01-01T00:00:00Z' WHERE id = 'run-q3'")
        .execute(db.pool())
        .await
        .unwrap();
    let items = attention(&db).await;
    assert_eq!(kinds(&items), vec![AttentionKind::Question]);
    let q = &items[0];
    assert_eq!(
        (q.urgency, q.title.as_str()),
        (Urgency::Decide, "Question q1?")
    );
    assert_eq!(q.employee.as_ref().unwrap().id, "e1");
    assert_eq!(q.link.screen, Screen::Questions);
    assert_eq!(q.link.route.as_deref(), Some("/questions"));

    let badges = DigestReader::new(&db)
        .badges(OWNER, &aai_digest::BadgeOptions::default())
        .await
        .unwrap();
    assert_eq!(badges.waiting_on_you.count, 1);
    assert_eq!(badges.by_employee[0].waiting_on_you, 1);
}
