mod common;

use aai_checkup::{CheckupConfig, FixAction, Severity, ids, run_checkup};
use aai_org::{EmployeeProfile, ModelPolicy};
use chrono::Duration;
use common::*;
use serde_json::json;

#[tokio::test]
async fn identical_run_failures_are_grouped_by_signature() {
    let db = db().await;
    healthy_baseline(&db).await;
    for (i, id) in ["0193aaaa-0001", "0193bbbb-0002", "0193cccc-0003"]
        .iter()
        .enumerate()
    {
        run(
            &db,
            &format!("r{i}"),
            "failed",
            Duration::hours(i as i64 + 1),
            Some(&format!("account {id} rejected the key after {}s", 10 + i)),
        )
        .await;
    }
    // Different problem, below the threshold.
    run(&db, "r9", "failed", Duration::hours(2), Some("disk full")).await;
    // Same problem but outside the window.
    run(
        &db,
        "r8",
        "failed",
        Duration::days(3),
        Some("account 0193dddd-0004 rejected the key after 9s"),
    )
    .await;
    let report = check(&db).await;
    let found = only(&report, ids::RUNS_FAILING_ALIKE);
    assert_eq!(found.len(), 1, "{:#?}", report.findings);
    let f = found[0];
    assert_eq!(f.title, "3 runs failed the same way");
    assert_eq!(
        f.subject.as_ref().unwrap().id,
        "account <id> rejected the key after #s"
    );
    assert_eq!(f.details[1], "runs: r0, r1, r2");
    assert_eq!(
        f.fix.as_ref().unwrap().action,
        FixAction::OpenScreen {
            route: "/agents/r0".into()
        }
    );
}

#[tokio::test]
async fn repeated_model_and_tool_failures_are_grouped() {
    let db = db().await;
    healthy_baseline(&db).await;
    exec(
        &db,
        "INSERT INTO provider_accounts (id, provider, display_name, auth_method, created_at, updated_at) VALUES ('acct-1', 'openai', 'Work key', 'api_key', ?, ?)",
        &[json!(ago(Duration::days(9))), json!(ago(Duration::days(9)))],
    )
    .await;
    for i in 0..4 {
        usage(
            &db,
            &format!("u{i}"),
            Duration::hours(i + 1),
            None,
            None,
            None,
            Some("auth"),
        )
        .await;
    }
    usage(
        &db,
        "u-rate",
        Duration::hours(1),
        None,
        None,
        None,
        Some("rate_limit"),
    )
    .await;
    for i in 0..3 {
        exec(
            &db,
            "INSERT INTO tool_audit (id, at, run_id, employee_id, tool, args_digest, summary, decision, outcome, error_code)
             VALUES (?, ?, ?, 'emp-1', 'shell.run', 'd', 's', 'allowed', 'timeout', NULL)",
            &[json!(format!("ta{i}")), json!(ago(Duration::hours(1))), json!(format!("run{}", i % 2))],
        )
        .await;
    }
    let report = check(&db).await;
    let model = only(&report, ids::MODEL_CALLS_FAILING);
    assert_eq!(model.len(), 1);
    assert_eq!(model[0].title, "model-x on Work key failed 4 times");
    assert!(model[0].explanation.contains("(auth)"));
    let tool = only(&report, ids::TOOL_CALLS_FAILING);
    assert_eq!(tool.len(), 1);
    assert_eq!(tool[0].title, "The tool shell.run timed out 3 times");
    assert!(tool[0].explanation.contains("across 2 run(s)"));
}

#[tokio::test]
async fn working_runs_without_progress_are_stalled_but_waiting_runs_are_not() {
    let db = db().await;
    healthy_baseline(&db).await;
    run(&db, "busy-old", "coding", Duration::hours(2), None).await;
    run(&db, "busy-new", "working", Duration::minutes(5), None).await;
    run(
        &db,
        "waits",
        "waiting_for_approval",
        Duration::days(1),
        None,
    )
    .await;
    run(&db, "done", "completed", Duration::days(1), None).await;
    let report = check(&db).await;
    let found = only(&report, ids::RUN_STALLED);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].subject.as_ref().unwrap().id, "busy-old");
    assert_eq!(found[0].title, "A run has made no progress for 2 hours");
    assert_eq!(
        found[0].subject.as_ref().unwrap().name.as_deref(),
        Some("Write the release notes")
    );
}

#[tokio::test]
async fn an_unknown_run_status_is_could_not_check() {
    let db = db().await;
    healthy_baseline(&db).await;
    run(&db, "odd", "dancing", Duration::hours(2), None).await;
    let report = check(&db).await;
    assert_eq!(ids(&report), vec![ids::HLT_COULD_NOT_CHECK]);
}

#[tokio::test]
async fn old_pending_approvals_are_information() {
    let db = db().await;
    healthy_baseline(&db).await;
    for (id, age) in [("a1", Duration::hours(30)), ("a2", Duration::hours(2))] {
        exec(
            &db,
            "INSERT INTO tool_approvals (id, tool, tool_version, arguments, args_digest, summary, risk, effect, run_id, employee_id, workspace_root, status, created_at)
             VALUES (?, 'fs.write', '1', '{}', 'd', 's', 'high', 'write', 'r', 'e', 'w', 'pending', ?)",
            &[json!(id), json!(ago(age))],
        )
        .await;
    }
    let report = check(&db).await;
    assert_eq!(ids(&report), vec![ids::APPROVALS_WAITING]);
    assert_eq!(
        report.findings[0].title,
        "1 action(s) have waited over 1 day for your decision"
    );
}

#[tokio::test]
async fn an_unusually_expensive_task_is_reported_from_recorded_costs_only() {
    let db = db().await;
    healthy_baseline(&db).await;
    company(&db, "c1", "Acme", json!({}), None).await;
    for i in 0..5 {
        task(&db, &format!("t{i}"), "c1", &format!("Task {i}")).await;
        usage(
            &db,
            &format!("u{i}"),
            Duration::days(1),
            None,
            Some(&format!("t{i}")),
            Some(0.40),
            None,
        )
        .await;
    }
    task(&db, "big", "c1", "Rewrite everything").await;
    usage(
        &db,
        "ub1",
        Duration::days(1),
        None,
        Some("big"),
        Some(6.0),
        None,
    )
    .await;
    // Unpriced calls are never guessed.
    usage(&db, "ub2", Duration::days(1), None, Some("big"), None, None).await;
    let report = check(&db).await;
    let found = only(&report, ids::TASK_COST_OUTLIER);
    assert_eq!(found.len(), 1, "{:#?}", report.findings);
    assert_eq!(found[0].subject.as_ref().unwrap().id, "big");
    assert_eq!(found[0].title, "A task cost $6.00 — far more than usual");
    assert!(found[0].explanation.contains("typical task cost $0.40"));
    assert_eq!(found[0].details[0], "1 priced model call(s)");

    // Too few tasks to say what is usual: nothing is claimed.
    let strict = CheckupConfig {
        outlier_min_tasks: 50,
        ..CheckupConfig::default()
    };
    let quiet = run_checkup(&db, &strict, &context()).await;
    assert!(quiet.with_id(ids::TASK_COST_OUTLIER).next().is_none());
}

#[tokio::test]
async fn per_task_cost_limits_and_company_budgets_are_compared_with_recorded_spend() {
    let db = db().await;
    healthy_baseline(&db).await;
    company(&db, "c1", "Acme", json!({}), Some(10.0)).await;
    company(&db, "c2", "Beta", json!({}), Some(100.0)).await;
    company(&db, "c3", "Gamma", json!({}), Some(10.0)).await;
    let capped = EmployeeProfile {
        model_policy: ModelPolicy {
            max_cost_per_task_usd: Some(2.0),
            ..Default::default()
        },
        ..Default::default()
    };
    employee(
        &db,
        "e1",
        "c1",
        "Ada",
        serde_json::to_value(&capped).unwrap(),
        "working",
    )
    .await;
    employee(&db, "e2", "c2", "Bob", json!({}), "working").await;
    task(&db, "t1", "c1", "Landing page").await;
    task(&db, "t3", "c3", "Gamma task").await;
    usage(
        &db,
        "u1",
        Duration::hours(3),
        Some("e1"),
        Some("t1"),
        Some(7.5),
        None,
    )
    .await;
    usage(
        &db,
        "u2",
        Duration::hours(2),
        Some("e1"),
        Some("t1"),
        Some(4.0),
        None,
    )
    .await;
    usage(
        &db,
        "u3",
        Duration::hours(2),
        Some("e1"),
        Some("t1"),
        None,
        None,
    )
    .await;
    usage(
        &db,
        "u4",
        Duration::hours(2),
        Some("e2"),
        None,
        Some(85.0),
        None,
    )
    .await;
    // No employee recorded: attributed through the task's company.
    usage(
        &db,
        "u5",
        Duration::hours(2),
        None,
        Some("t3"),
        Some(3.0),
        None,
    )
    .await;
    // Last month does not count toward this month's budget.
    usage(
        &db,
        "u6",
        Duration::days(40),
        Some("e2"),
        None,
        Some(500.0),
        None,
    )
    .await;

    let report = check(&db).await;
    let cap = only(&report, ids::TASK_OVER_EMPLOYEE_CAP);
    assert_eq!(cap.len(), 1);
    assert_eq!(
        cap[0].title,
        "Ada spent $11.50 on one task, over their $2.00 limit"
    );

    let budgets = only(&report, ids::COMPANY_OVER_BUDGET);
    assert_eq!(budgets.len(), 2, "{:#?}", budgets);
    assert_eq!(budgets[0].severity, Severity::High);
    assert_eq!(budgets[0].subject.as_ref().unwrap().id, "c1");
    assert!(
        budgets[0]
            .details
            .iter()
            .any(|d| d == "spent at least $11.50 of $10.00")
    );
    assert!(
        budgets[0]
            .details
            .iter()
            .any(|d| d.starts_with("1 call(s) had no known price"))
    );
    assert_eq!(budgets[1].severity, Severity::Warn);
    assert_eq!(budgets[1].title, "Beta has used 85% of its monthly budget");
    // Gamma spent $3 of $10: below the warning line.
}
