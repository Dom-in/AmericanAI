use super::*;

fn now() -> DateTime<Utc> {
    DateTime::<Utc>::UNIX_EPOCH + Duration::days(20_000)
}

fn task(id: &str, status: &str) -> RiskTask {
    RiskTask {
        id: id.into(),
        title: format!("Task {id}"),
        status: status.into(),
        assigned: true,
        priority: "normal".into(),
        deadline: None,
        status_since: None,
        status_reason: None,
        budget_usd: None,
        known_cost_usd: None,
    }
}

fn input(tasks: Vec<RiskTask>) -> RiskInput {
    RiskInput {
        project_status: "active".into(),
        tasks,
        dependencies: vec![],
        milestones: vec![],
        last_status_change: Some(now() - Duration::hours(1)),
        now: now(),
    }
}

#[test]
fn overdue_task_rule() {
    let mut late = task("a", "in_progress");
    late.deadline = Some(now() - Duration::days(3));
    let mut late_unowned = task("b", "ready");
    late_unowned.deadline = Some(now() - Duration::hours(5));
    late_unowned.assigned = false;
    let mut done_late = task("c", "completed");
    done_late.deadline = Some(now() - Duration::days(3));
    let mut future = task("d", "in_progress");
    future.deadline = Some(now() + Duration::days(1));
    let f = rule_overdue_task(&input(vec![late, late_unowned, done_late, future]));
    assert_eq!(f.len(), 2);
    assert_eq!(f[0].severity, Severity::Medium);
    assert!(f[0].message.contains("3 days past its deadline"));
    assert_eq!(f[1].severity, Severity::High);
    assert!(f[1].message.contains("nobody is assigned"));
}

#[test]
fn failed_task_rule_escalates_when_work_depends_on_it() {
    let mut failed = task("a", "failed");
    failed.status_reason = Some("tests do not pass".into());
    let mut i = input(vec![failed, task("b", "ready"), task("c", "failed")]);
    i.dependencies = vec![RiskDependency {
        task_id: "b".into(),
        depends_on_id: "a".into(),
        depends_on_title: "Task a".into(),
        depends_on_status: "failed".into(),
    }];
    let f = rule_failed_task(&i);
    assert_eq!(f.len(), 2);
    assert_eq!(f[0].severity, Severity::High);
    assert!(f[0].message.contains("tests do not pass") && f[0].message.contains("1 unfinished"));
    assert_eq!(f[1].severity, Severity::Medium);
}

#[test]
fn blocked_task_rule_reports_reason_and_duration() {
    let mut short = task("a", "blocked");
    short.status_since = Some(now() - Duration::hours(4));
    short.status_reason = Some("waiting for API key".into());
    let mut long = task("b", "blocked");
    long.status_since = Some(now() - Duration::days(5));
    let f = rule_blocked_task(&input(vec![short, long, task("c", "ready")]));
    assert_eq!(f.len(), 2);
    assert_eq!(f[0].severity, Severity::Medium);
    assert!(f[0].message.contains("for 4 hours: waiting for API key"));
    assert_eq!(f[1].severity, Severity::High);
    assert!(f[1].message.contains("no reason recorded"));
}

#[test]
fn broken_dependency_rule_ignores_finished_dependents() {
    let mut i = input(vec![task("a", "ready"), task("b", "completed")]);
    let dep = |task: &str, status: &str| RiskDependency {
        task_id: task.into(),
        depends_on_id: "x".into(),
        depends_on_title: "Upstream".into(),
        depends_on_status: status.into(),
    };
    i.dependencies = vec![
        dep("a", "cancelled"),
        dep("b", "failed"),
        dep("a", "in_progress"),
    ];
    let f = rule_broken_dependency(&i);
    assert_eq!(f.len(), 1);
    assert!(
        f[0].message
            .contains("depends on \"Upstream\", which is cancelled")
    );
}

#[test]
fn milestone_overdue_rule() {
    let mut i = input(vec![task("a", "ready")]);
    let m = |id: &str, due: i64, reached: bool| RiskMilestone {
        id: id.into(),
        name: format!("M{id}"),
        due_date: Some(now() + Duration::days(due)),
        reached_at: reached.then(now),
    };
    i.milestones = vec![m("1", -2, false), m("2", -2, true), m("3", 2, false)];
    let f = rule_milestone_overdue(&i);
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].milestone_id.as_deref(), Some("1"));
    assert!(f[0].message.contains("due 2 days ago"));
}

#[test]
fn stalled_rule_needs_history_and_an_active_project() {
    let mut i = input(vec![task("a", "ready")]);
    assert!(rule_stalled(&i).unwrap().is_empty());
    i.last_status_change = Some(now() - Duration::days(STALL_DAYS));
    let f = rule_stalled(&i).unwrap();
    assert_eq!(f.len(), 1);
    assert!(f[0].message.contains("7 days"));
    i.project_status = "paused".into();
    assert!(rule_stalled(&i).unwrap().is_empty());
    i.project_status = "active".into();
    i.last_status_change = None;
    assert!(rule_stalled(&i).is_err());
    i.tasks = vec![task("a", "completed")];
    assert!(rule_stalled(&i).unwrap().is_empty());
}

#[test]
fn no_actionable_work_rule() {
    let stuck = input(vec![
        task("a", "blocked"),
        task("b", "failed"),
        task("c", "completed"),
    ]);
    let f = rule_no_actionable_work(&stuck);
    assert_eq!(f.len(), 1);
    assert!(f[0].message.contains("1 blocked, 1 failed"));
    let moving = input(vec![task("a", "blocked"), task("b", "ready")]);
    assert!(rule_no_actionable_work(&moving).is_empty());
    let done = input(vec![task("a", "completed")]);
    assert!(rule_no_actionable_work(&done).is_empty());
}

#[test]
fn over_budget_rule_needs_both_numbers() {
    let mut over = task("a", "in_progress");
    over.budget_usd = Some(5.0);
    over.known_cost_usd = Some(7.5);
    let mut within = task("b", "in_progress");
    within.budget_usd = Some(5.0);
    within.known_cost_usd = Some(4.0);
    let mut unknown_cost = task("c", "in_progress");
    unknown_cost.budget_usd = Some(5.0);
    let f = rule_over_budget(&input(vec![over, within, unknown_cost]));
    assert_eq!(f.len(), 1);
    assert!(
        f[0].message
            .contains("at least $7.50 against a budget of $5.00")
    );
}

#[test]
fn assessment_status() {
    let empty = RiskInput {
        tasks: vec![],
        ..input(vec![])
    };
    assert_eq!(assess(&empty).status, RiskStatus::NoData);
    assert_eq!(
        assess(&input(vec![task("a", "ready")])).status,
        RiskStatus::NoRuleFired
    );
    let a = assess(&input(vec![task("a", "failed"), task("b", "ready")]));
    assert_eq!(a.status, RiskStatus::AtRisk);
    let a = assess(&input(vec![task("a", "blocked")]));
    assert_eq!(a.status, RiskStatus::Blocked);
    assert_eq!(a.findings[0].severity, Severity::High);
    let mut i = input(vec![task("a", "ready")]);
    i.last_status_change = None;
    let a = assess(&i);
    assert_eq!(a.status, RiskStatus::NoRuleFired);
    assert_eq!(a.not_evaluated.len(), 1);
}

#[test]
fn every_rule_is_documented() {
    for r in RiskRule::ALL {
        assert!(!r.code().is_empty() && !r.description().is_empty());
    }
}
