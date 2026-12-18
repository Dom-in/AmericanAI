//! Project progress, milestones, cost, risk rules, burn chart and forecast.

use crate::seed::{TaskSeed, UsageSeed, World, at, range};
use aai_analytics::projects::ProgressBasis;
use aai_analytics::projects::risk::{RiskRule, RiskStatus, Severity};
use aai_analytics::{AnalyticsService, Bucket, Page, UtcOffset};

fn rules(p: &aai_analytics::projects::ProjectReport) -> Vec<RiskRule> {
    let mut r: Vec<RiskRule> = p.risk.findings.iter().map(|f| f.rule).collect();
    r.sort();
    r.dedup();
    r
}

#[tokio::test]
async fn progress_comes_strictly_from_task_state() {
    let w = World::new().await;
    let p = w.project("Apollo", "active", "2026-02-01T00:00:00Z").await;
    // No tasks: no percentage.
    let report = w.svc.project_report(p, UtcOffset::UTC).await.unwrap();
    assert_eq!(report.completion.value, None);

    // Effort-weighted while every counted task has an estimate.
    let parent = w
        .task(
            TaskSeed::new("Epic", "in_progress")
                .project(p)
                .effort(100.0),
        )
        .await;
    let mut child = TaskSeed::new("Part 1", "completed")
        .project(p)
        .effort(3.0)
        .completed("2026-03-05T00:00:00Z");
    child.parent = Some(parent);
    w.task(child).await;
    let mut child = TaskSeed::new("Part 2", "ready").project(p).effort(1.0);
    child.parent = Some(parent);
    w.task(child).await;
    w.task(
        TaskSeed::new("Dropped", "cancelled")
            .project(p)
            .effort(50.0),
    )
    .await;
    let report = w.svc.project_report(p, UtcOffset::UTC).await.unwrap();
    let c = report.completion.value.unwrap();
    assert_eq!(c.basis, ProgressBasis::Effort);
    assert_eq!(
        (c.done, c.total, c.percent),
        (3.0, 4.0, 75.0),
        "the parent is represented by its live children"
    );
    let counts = report.counts.value.as_ref().unwrap();
    assert_eq!(
        (
            counts.total,
            counts.completed,
            counts.cancelled,
            counts.remaining
        ),
        (4, 1, 1, 2)
    );

    // One task without an estimate switches the whole project to task counting.
    w.task(TaskSeed::new("Unsized", "ready").project(p)).await;
    let report = w.svc.project_report(p, UtcOffset::UTC).await.unwrap();
    let c = report.completion.value.unwrap();
    assert_eq!(c.basis, ProgressBasis::TaskCount);
    assert_eq!((c.done, c.total), (1.0, 3.0));

    // A task of another project changes nothing here.
    let other = w.project("Other", "active", "2026-02-01T00:00:00Z").await;
    w.task(
        TaskSeed::new("Elsewhere", "completed")
            .project(other)
            .completed("2026-03-05T00:00:00Z"),
    )
    .await;
    let again = w.svc.project_report(p, UtcOffset::UTC).await.unwrap();
    assert_eq!(again.counts.value.as_ref().unwrap().total, 5);
}

#[tokio::test]
async fn milestones_and_cost_to_date() {
    let w = World::new().await;
    let p = w.project("Apollo", "active", "2026-02-01T00:00:00Z").await;
    let done = w
        .milestone(
            p,
            "Alpha",
            Some("2026-03-10T00:00:00Z"),
            Some("2026-03-08T00:00:00Z"),
        )
        .await;
    let late = w
        .milestone(p, "Beta", Some("2026-03-15T00:00:00Z"), None)
        .await;
    w.milestone(p, "Gamma", Some("2026-05-01T00:00:00Z"), None)
        .await;
    let mut t = TaskSeed::new("A1", "completed")
        .project(p)
        .completed("2026-03-08T00:00:00Z");
    t.milestone = Some(done.clone());
    let a1 = w.task(t).await;
    let mut t = TaskSeed::new("B1", "completed")
        .project(p)
        .completed("2026-03-12T00:00:00Z");
    t.milestone = Some(late.clone());
    w.task(t).await;
    let mut t = TaskSeed::new("B2", "in_progress").project(p);
    t.milestone = Some(late.clone());
    let b2 = w.task(t).await;
    let acc = w.account("Main", "anthropic", None).await;
    w.usage(UsageSeed::ok(acc, "2026-02-20T10:00:00Z", 1.5).task(a1))
        .await;
    w.usage(UsageSeed::ok(acc, "2026-03-11T10:00:00Z", 2.5).task(b2))
        .await;
    w.usage(UsageSeed::unpriced(acc, "2026-03-12T10:00:00Z").task(b2))
        .await;
    w.usage(UsageSeed::ok(acc, "2026-03-12T10:00:00Z", 99.0))
        .await; // not this project

    let r = w.svc.project_report(p, UtcOffset::UTC).await.unwrap();
    let m = |name: &str| r.milestones.iter().find(|m| m.name == name).unwrap();
    assert!(!m("Alpha").overdue);
    assert_eq!(m("Alpha").completion.value.map(|c| c.percent), Some(100.0));
    assert!(m("Beta").overdue);
    assert_eq!(m("Beta").completion.value.map(|c| c.percent), Some(50.0));
    assert!(!m("Gamma").overdue);
    assert_eq!(
        m("Gamma").completion.value,
        None,
        "a milestone without tasks has no percentage"
    );

    assert_eq!(r.usage_to_date.requests.value, Some(3));
    assert_eq!(r.usage_to_date.cost_usd.value, Some(4.0));
    assert!(r.usage_to_date.cost_usd.lower_bound);
    assert_eq!(
        (
            r.usage_to_date.cost_usd.coverage.known,
            r.usage_to_date.cost_usd.coverage.total
        ),
        (2, 3)
    );
    assert_eq!(r.tasks_without_usage.value, Some(1));
    assert!(rules(&r).contains(&RiskRule::MilestoneOverdue));

    let list = w
        .svc
        .project_summaries(w.company, Page::default(), UtcOffset::UTC)
        .await
        .unwrap();
    assert_eq!(list.total, 1);
    assert_eq!(list.items[0].cost_to_date_usd.value, Some(4.0));
    assert_eq!(list.items[0].risk_status, RiskStatus::AtRisk);
    assert!(
        list.items[0]
            .top_finding
            .as_deref()
            .is_some_and(|f| f.contains("Beta"))
    );
}

#[tokio::test]
async fn each_risk_rule_fires_from_stored_rows_with_a_concrete_reason() {
    let w = World::new().await;
    let quiet = w.project("Quiet", "active", "2026-02-01T00:00:00Z").await;
    let t = w
        .task(TaskSeed::new("Fine", "in_progress").project(quiet))
        .await;
    w.history(t, None, "in_progress", "2026-03-19T00:00:00Z")
        .await;
    let r = w.svc.project_report(quiet, UtcOffset::UTC).await.unwrap();
    assert_eq!(r.risk.status, RiskStatus::NoRuleFired);
    assert!(r.risk.findings.is_empty() && r.risk.not_evaluated.is_empty());

    // overdue_task
    let p = w.project("Overdue", "active", "2026-02-01T00:00:00Z").await;
    let t = w
        .task(
            TaskSeed::new("Ship it", "in_progress")
                .project(p)
                .deadline("2026-03-17T12:00:00Z"),
        )
        .await;
    w.history(t, None, "in_progress", "2026-03-19T00:00:00Z")
        .await;
    let r = w.svc.project_report(p, UtcOffset::UTC).await.unwrap();
    assert_eq!(rules(&r), [RiskRule::OverdueTask]);
    assert_eq!(
        r.risk.findings[0].severity,
        Severity::High,
        "nobody is assigned"
    );
    assert!(
        r.risk.findings[0]
            .message
            .contains("\"Ship it\" is 3 days past its deadline")
    );
    assert_eq!(r.risk.findings[0].task_id, Some(t.to_string()));

    // failed_task + broken_dependency
    let p = w.project("Broken", "active", "2026-02-01T00:00:00Z").await;
    let mut seed = TaskSeed::new("Compile", "failed").project(p);
    seed.reason = Some("linker error".into());
    let failed = w.task(seed).await;
    let waiting = w.task(TaskSeed::new("Package", "ready").project(p)).await;
    w.depends(waiting, failed).await;
    w.history(waiting, None, "ready", "2026-03-19T00:00:00Z")
        .await;
    let r = w.svc.project_report(p, UtcOffset::UTC).await.unwrap();
    assert_eq!(
        rules(&r),
        [RiskRule::FailedTask, RiskRule::BrokenDependency]
    );
    let f = r
        .risk
        .findings
        .iter()
        .find(|f| f.rule == RiskRule::FailedTask)
        .unwrap();
    assert!(
        f.message.contains("linker error")
            && f.message.contains("1 unfinished task(s) depend on it")
    );
    let f = r
        .risk
        .findings
        .iter()
        .find(|f| f.rule == RiskRule::BrokenDependency)
        .unwrap();
    assert!(
        f.message
            .contains("\"Package\" (ready) depends on \"Compile\", which is failed")
    );
    // An authorised override waives the dependency.
    sqlx::query(
        "INSERT INTO task_dependency_overrides (task_id, depends_on_id, actor, justification, created_at)
         VALUES (?, ?, '{\"kind\":\"owner\"}', 'ship anyway', '2026-03-19T00:00:00.000000Z')",
    )
    .bind(waiting.to_string())
    .bind(failed.to_string())
    .execute(w.pool())
    .await
    .unwrap();
    let r = w.svc.project_report(p, UtcOffset::UTC).await.unwrap();
    assert_eq!(rules(&r), [RiskRule::FailedTask]);

    // blocked_task + no_actionable_work => Blocked
    let p = w.project("Stuck", "active", "2026-02-01T00:00:00Z").await;
    let mut seed = TaskSeed::new("Deploy", "blocked").project(p);
    seed.reason = Some("waiting for credentials".into());
    seed.status_changed = Some(at("2026-03-16T12:00:00Z"));
    let t = w.task(seed).await;
    w.history(t, None, "blocked", "2026-03-16T12:00:00Z").await;
    let r = w.svc.project_report(p, UtcOffset::UTC).await.unwrap();
    assert_eq!(
        rules(&r),
        [RiskRule::BlockedTask, RiskRule::NoActionableWork]
    );
    assert_eq!(r.risk.status, RiskStatus::Blocked);
    let f = r
        .risk
        .findings
        .iter()
        .find(|f| f.rule == RiskRule::BlockedTask)
        .unwrap();
    assert_eq!(f.severity, Severity::High, "blocked for four days");
    assert!(
        f.message
            .contains("blocked for 4 days: waiting for credentials")
    );

    // stalled
    let p = w.project("Sleepy", "active", "2026-02-01T00:00:00Z").await;
    let t = w.task(TaskSeed::new("Someday", "ready").project(p)).await;
    w.history(t, None, "ready", "2026-03-05T12:00:00Z").await;
    let r = w.svc.project_report(p, UtcOffset::UTC).await.unwrap();
    assert_eq!(rules(&r), [RiskRule::Stalled]);
    assert!(
        r.risk.findings[0]
            .message
            .contains("no task has changed status for 15 days while 1 task(s) are unfinished")
    );
    // Without any recorded status change the rule is reported as not evaluated.
    let p = w
        .project("Unrecorded", "active", "2026-02-01T00:00:00Z")
        .await;
    w.task(TaskSeed::new("Legacy", "ready").project(p)).await;
    let r = w.svc.project_report(p, UtcOffset::UTC).await.unwrap();
    assert!(r.risk.findings.is_empty());
    assert_eq!(r.risk.not_evaluated.len(), 1);
    assert!(r.risk.not_evaluated[0].starts_with("stalled"));

    // over_budget
    let p = w.project("Pricey", "active", "2026-02-01T00:00:00Z").await;
    let mut seed = TaskSeed::new("Research", "in_progress").project(p);
    seed.budget_usd = Some(2.0);
    let t = w.task(seed).await;
    w.history(t, None, "in_progress", "2026-03-19T00:00:00Z")
        .await;
    let acc = w.account("Main", "anthropic", None).await;
    w.usage(UsageSeed::ok(acc, "2026-03-19T10:00:00Z", 1.5).task(t))
        .await;
    let r = w.svc.project_report(p, UtcOffset::UTC).await.unwrap();
    assert!(r.risk.findings.is_empty(), "within budget");
    w.usage(UsageSeed::ok(acc, "2026-03-19T11:00:00Z", 1.0).task(t))
        .await;
    let r = w.svc.project_report(p, UtcOffset::UTC).await.unwrap();
    assert_eq!(rules(&r), [RiskRule::OverBudget]);
    assert!(
        r.risk.findings[0]
            .message
            .contains("at least $2.50 against a budget of $2.00")
    );
}

#[tokio::test]
async fn burn_chart_uses_recorded_times_and_stops_at_now() {
    let w = World::new().await;
    let p = w.project("Apollo", "active", "2026-03-01T00:00:00Z").await;
    w.task(
        TaskSeed::new("A", "completed")
            .project(p)
            .created("2026-03-02T10:00:00Z")
            .completed("2026-03-04T10:00:00Z"),
    )
    .await;
    w.task(
        TaskSeed::new("B", "completed")
            .project(p)
            .created("2026-03-02T11:00:00Z")
            .completed("2026-03-18T10:00:00Z"),
    )
    .await;
    w.task(
        TaskSeed::new("C", "in_progress")
            .project(p)
            .created("2026-03-10T10:00:00Z"),
    )
    .await;
    let cancelled = w
        .task(
            TaskSeed::new("D", "cancelled")
                .project(p)
                .created("2026-03-03T10:00:00Z"),
        )
        .await;
    w.history(cancelled, None, "ready", "2026-03-03T10:00:00Z")
        .await;
    w.history(
        cancelled,
        Some("ready"),
        "cancelled",
        "2026-03-11T10:00:00Z",
    )
    .await;
    // Cancelled with no record of when: left out and reported.
    w.task(
        TaskSeed::new("E", "cancelled")
            .project(p)
            .created("2026-03-03T10:00:00Z"),
    )
    .await;

    let r = range("2026-03-02T00:00:00Z", "2026-03-30T00:00:00Z");
    let burn = w.svc.burn_chart(p, &r, Bucket::Week).await.unwrap();
    assert_eq!(burn.cancelled_without_time, 1);
    assert_eq!(burn.basis.value, Some(4));
    assert_eq!(
        (burn.basis.coverage.known, burn.basis.coverage.total),
        (4, 5)
    );
    let got: Vec<(&str, u64, u64, u64, bool)> = burn
        .points
        .iter()
        .map(|pt| {
            (
                pt.bucket.key.as_str(),
                pt.scope,
                pt.completed,
                pt.remaining,
                pt.partial,
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            ("2026-03-02", 3, 1, 2, false), // A, B, D created; A done
            ("2026-03-09", 3, 1, 2, false), // C created, D cancelled
            ("2026-03-16", 3, 2, 1, true),  // B done; the week is still running
        ],
        "the week starting 2026-03-23 is in the future and is not invented"
    );

    let daily = w
        .svc
        .burn_chart(
            p,
            &range("2026-03-10T00:00:00Z", "2026-03-13T00:00:00Z"),
            Bucket::Day,
        )
        .await
        .unwrap();
    let got: Vec<(u64, u64)> = daily
        .points
        .iter()
        .map(|pt| (pt.scope, pt.completed))
        .collect();
    assert_eq!(got, [(4, 1), (3, 1), (3, 1)]);
}

#[tokio::test]
async fn forecast_needs_history_and_is_labelled_as_a_projection() {
    let w = World::new().await;
    let p = w.project("Apollo", "active", "2026-01-05T00:00:00Z").await;
    for i in 0..6 {
        w.task(TaskSeed::new(&format!("Open {i}"), "ready").project(p))
            .await;
    }
    // Two completions, in one week: under both thresholds.
    for d in ["2026-03-10", "2026-03-11"] {
        w.task(
            TaskSeed::new("Done", "completed")
                .project(p)
                .completed(&format!("{d}T10:00:00Z")),
        )
        .await;
    }
    let r = w.svc.project_report(p, UtcOffset::UTC).await.unwrap();
    assert_eq!(r.forecast.value, None);
    assert!(
        r.forecast
            .withheld
            .as_deref()
            .is_some_and(|x| x.contains("5 completed tasks")),
        "{:?}",
        r.forecast.withheld
    );
    assert!(r.forecast.is_projection);

    // Throughput: 2 per week over the four complete weeks before this one.
    for d in [
        "2026-02-17",
        "2026-02-18",
        "2026-02-24",
        "2026-02-25",
        "2026-03-03",
        "2026-03-04",
    ] {
        w.task(
            TaskSeed::new("Done", "completed")
                .project(p)
                .completed(&format!("{d}T10:00:00Z")),
        )
        .await;
    }
    let r = w.svc.project_report(p, UtcOffset::UTC).await.unwrap();
    let recent: Vec<(&str, u64, bool)> = r
        .throughput
        .iter()
        .rev()
        .take(5)
        .map(|t| (t.week.key.as_str(), t.completed, t.partial))
        .collect();
    assert_eq!(
        recent,
        [
            ("2026-03-16", 0, true),
            ("2026-03-09", 2, false),
            ("2026-03-02", 2, false),
            ("2026-02-23", 2, false),
            ("2026-02-16", 2, false),
        ]
    );
    // Ten complete weeks since the project began (Jan 5): 8 completions, 6 tasks remain.
    let f = &r.forecast;
    assert_eq!(f.samples, 10);
    assert!(f.withheld.is_none());
    assert_eq!(f.value, Some(6.0 / 0.8));
    assert_eq!(f.low, Some(3.0), "at the 75th percentile week (2 per week)");
    assert_eq!(
        f.high, None,
        "the 25th percentile week completed nothing: no upper bound"
    );
    assert!(f.method.contains("assumes the scope"));

    // A finished project has nothing to forecast.
    let done = w.project("Done", "completed", "2026-01-05T00:00:00Z").await;
    w.task(
        TaskSeed::new("Only", "completed")
            .project(done)
            .completed("2026-03-10T10:00:00Z"),
    )
    .await;
    let r = w.svc.project_report(done, UtcOffset::UTC).await.unwrap();
    assert_eq!(r.forecast.value, None);
    assert!(
        r.forecast
            .withheld
            .as_deref()
            .is_some_and(|x| x.contains("no task is unfinished"))
    );

    // "As of" an earlier date the same data gives the earlier answer.
    let earlier = AnalyticsService::as_of(w.db.clone(), at("2026-02-01T00:00:00Z"));
    let r = earlier.project_report(p, UtcOffset::UTC).await.unwrap();
    assert_eq!(r.forecast.value, None);
}
