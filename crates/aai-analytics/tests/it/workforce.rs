//! Workforce figures from tasks, status history, runs, tools, handovers and events.

use crate::seed::{TaskSeed, UsageSeed, World, march};
use aai_analytics::workforce::{GroupKind, WorkforceGroup, WorkforceRow};
use aai_analytics::{Filter, Page};
use serde_json::json;

struct Team {
    w: World,
    ada: aai_core::id::EmployeeId,
    bob: aai_core::id::EmployeeId,
    eng: aai_core::id::DepartmentId,
}

/// Ada (Engineering) and Bob (no department) with a small, fully specified history.
async fn team() -> Team {
    let w = World::new().await;
    let eng = w.department("Engineering").await;
    let ada = w.employee("Ada", Some(eng)).await;
    let bob = w.employee("Bob", None).await;
    let acc = w.account("Main", "anthropic", None).await;

    // t1: accepted first time. Lead 4 days, cycle 2 days.
    let t1 = w
        .task(
            TaskSeed::new("Clean task", "completed")
                .assignee(ada)
                .created("2026-03-02T00:00:00Z")
                .started("2026-03-04T00:00:00Z")
                .completed("2026-03-06T00:00:00Z"),
        )
        .await;
    w.history(t1, None, "ready", "2026-03-02T00:00:00Z").await;
    w.history(t1, Some("ready"), "in_progress", "2026-03-04T00:00:00Z")
        .await;
    w.history(t1, Some("in_progress"), "reviewing", "2026-03-05T00:00:00Z")
        .await;
    w.history(t1, Some("reviewing"), "completed", "2026-03-06T00:00:00Z")
        .await;
    w.usage(
        UsageSeed::ok(acc, "2026-03-04T10:00:00Z", 2.0)
            .employee(ada)
            .task(t1),
    )
    .await;
    w.usage(
        UsageSeed::ok(acc, "2026-03-05T10:00:00Z", 1.0)
            .employee(ada)
            .task(t1),
    )
    .await;

    // t2: sent back once, blocked for 12 hours, failed once. Lead 8 days, cycle 6 days.
    let t2 = w
        .task(
            TaskSeed::new("Reworked task", "completed")
                .assignee(ada)
                .created("2026-03-02T00:00:00Z")
                .started("2026-03-04T00:00:00Z")
                .completed("2026-03-10T00:00:00Z"),
        )
        .await;
    w.history(t2, None, "ready", "2026-03-02T00:00:00Z").await;
    w.history(t2, Some("ready"), "in_progress", "2026-03-04T00:00:00Z")
        .await;
    w.history(t2, Some("in_progress"), "blocked", "2026-03-05T00:00:00Z")
        .await;
    w.history(t2, Some("blocked"), "in_progress", "2026-03-05T12:00:00Z")
        .await;
    w.history(t2, Some("in_progress"), "reviewing", "2026-03-06T00:00:00Z")
        .await;
    w.history(t2, Some("reviewing"), "in_progress", "2026-03-07T00:00:00Z")
        .await;
    w.history(t2, Some("in_progress"), "failed", "2026-03-08T00:00:00Z")
        .await;
    w.history(t2, Some("failed"), "ready", "2026-03-08T06:00:00Z")
        .await;
    w.history(t2, Some("ready"), "in_progress", "2026-03-08T12:00:00Z")
        .await;
    w.history(t2, Some("in_progress"), "testing", "2026-03-09T00:00:00Z")
        .await;
    w.history(t2, Some("testing"), "completed", "2026-03-10T00:00:00Z")
        .await;
    w.usage(
        UsageSeed::ok(acc, "2026-03-06T10:00:00Z", 5.0)
            .employee(ada)
            .task(t2),
    )
    .await;
    w.usage(
        UsageSeed::unpriced(acc, "2026-03-07T10:00:00Z")
            .employee(ada)
            .task(t2),
    )
    .await;

    // t3: completed without review, before status history existed, no usage at all.
    w.task(
        TaskSeed::new("Old task", "completed")
            .assignee(ada)
            .created("2026-03-01T00:00:00Z")
            .completed("2026-03-03T00:00:00Z"),
    )
    .await;

    // Open work: one in review for Ada, one overdue and one blocked for Bob, one unassigned.
    w.task(
        TaskSeed::new("In review", "reviewing")
            .assignee(ada)
            .effort(3.0),
    )
    .await;
    w.task(
        TaskSeed::new("Late", "in_progress")
            .assignee(bob)
            .deadline("2026-03-15T00:00:00Z"),
    )
    .await;
    let blocked = w
        .task(TaskSeed::new("Stuck", "blocked").assignee(bob))
        .await;
    w.history(blocked, None, "ready", "2026-03-18T00:00:00Z")
        .await;
    w.history(blocked, Some("ready"), "blocked", "2026-03-19T12:00:00Z")
        .await; // open: 24h until now
    w.task(TaskSeed::new("Nobody's", "ready")).await;

    // Ada's run: working 2h, blocked 3h, working 1h, completed.
    let run = w
        .run(
            ada,
            Some(t1),
            "completed",
            "2026-03-04T08:00:00Z",
            Some("2026-03-04T14:00:00Z"),
            12,
        )
        .await;
    w.status_event(run, ada, "2026-03-04T08:00:00Z", "working")
        .await;
    w.status_event(run, ada, "2026-03-04T10:00:00Z", "blocked")
        .await;
    w.status_event(run, ada, "2026-03-04T13:00:00Z", "working")
        .await;
    w.status_event(run, ada, "2026-03-04T14:00:00Z", "completed")
        .await;
    w.event(
        "agent_blocked",
        "2026-03-04T10:00:00Z",
        json!({"employee_id": ada, "run_id": run, "reason": "need key"}),
    )
    .await;
    for outcome in ["success", "success", "error"] {
        w.tool_audit(run, ada, outcome, "2026-03-04T09:00:00Z")
            .await;
    }
    w.tool_execution(run, "succeeded", "2026-03-04T09:00:00Z")
        .await;
    w.tool_execution(run, "uncertain", "2026-03-04T09:30:00Z")
        .await;
    w.handover(run, ada, "usage_limit", "2026-03-04T11:00:00Z")
        .await;

    // Bob's run failed; a task moved from Bob to Ada.
    w.run(
        bob,
        None,
        "failed",
        "2026-03-12T08:00:00Z",
        Some("2026-03-12T09:00:00Z"),
        4,
    )
    .await;
    w.event(
        "task_assigned",
        "2026-03-06T00:00:00Z",
        json!({"task_id": t2, "assignee_id": ada, "previous_assignee_id": bob}),
    )
    .await;
    w.event(
        "task_assigned",
        "2026-03-02T00:00:00Z",
        json!({"task_id": t1, "assignee_id": ada, "previous_assignee_id": null}),
    )
    .await;
    Team { w, ada, bob, eng }
}

fn find<'a>(rows: &'a [WorkforceRow], name: &str) -> &'a WorkforceRow {
    rows.iter()
        .find(|r| r.key.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no row named {name}"))
}

#[tokio::test]
async fn per_employee_figures() {
    let t = team().await;
    let rows =
        t.w.svc
            .workforce(
                &Filter::company(t.w.company),
                &march(),
                WorkforceGroup::Employee,
                Page::default(),
            )
            .await
            .unwrap();
    assert_eq!(rows.total, 3, "Ada, Bob and the unassigned row");
    let ada = find(&rows.items, "Ada");
    assert_eq!(ada.key.id, Some(t.ada.to_string()));

    assert_eq!(ada.tasks.completed.value, Some(3));
    assert_eq!(ada.tasks.failures.value, Some(1));
    assert_eq!(ada.tasks.in_review_now.value, Some(1));
    assert_eq!(ada.tasks.failed_now.value, Some(0));

    // Lead times 2, 4 and 8 days; cycle time known for two of the three.
    let lead = ada.tasks.lead_time_seconds.value.as_ref().unwrap();
    assert_eq!(
        (lead.count, lead.min, lead.p50, lead.max),
        (3, 2.0 * 86_400.0, 4.0 * 86_400.0, 8.0 * 86_400.0)
    );
    let cycle = &ada.tasks.cycle_time_seconds;
    let d = cycle.value.as_ref().unwrap();
    assert_eq!((d.count, d.p50, d.max), (2, 2.0 * 86_400.0, 6.0 * 86_400.0));
    assert_eq!(
        (cycle.coverage.known, cycle.coverage.total),
        (2, 3),
        "the task without started_at is counted as missing"
    );

    // Two of the three completed tasks went through review; one was sent back.
    let fta = &ada.review.first_time_acceptance_rate;
    assert_eq!(fta.value, Some(0.5));
    assert_eq!((fta.coverage.known, fta.coverage.total), (2, 3));
    assert!(
        fta.coverage
            .note
            .as_deref()
            .is_some_and(|n| n.contains("1 completed task(s) have an incomplete"))
    );
    assert_eq!(ada.review.rework_transitions.value, Some(1));

    assert_eq!(ada.blockers.tasks_blocked.value, Some(1));
    assert_eq!(ada.blockers.blocked_task_seconds.value, Some(12.0 * 3600.0));
    assert_eq!(ada.blockers.blockers_raised.value, Some(1));

    let agent = ada.agent.value.as_ref().unwrap();
    assert_eq!(
        (agent.runs_started, agent.runs_completed, agent.runs_failed),
        (1, 1, 0)
    );
    assert_eq!((agent.steps, agent.model_switches), (12, 1));
    assert_eq!(agent.tool_calls_by_outcome.get("success"), Some(&2));
    assert_eq!(agent.tool_calls_by_outcome.get("error"), Some(&1));
    assert_eq!(agent.tool_duration_ms, 750);
    assert_eq!(agent.tool_executions_by_status.get("uncertain"), Some(&1));
    assert_eq!(agent.handovers_written.get("usage_limit"), Some(&1));
    assert_eq!(
        (agent.tasks_reassigned_in, agent.tasks_reassigned_out),
        (1, 0)
    );

    let status = ada.agent_status_seconds.value.as_ref().unwrap();
    assert_eq!(status.get("working"), Some(&(3.0 * 3600.0)));
    assert_eq!(status.get("blocked"), Some(&(3.0 * 3600.0)));
    assert!(!status.contains_key("completed"));

    // Cost: $3 for t1 (fully known) + at least $5 for t2; t3 has no usage at all.
    let cost = &ada.cost_per_completed_task;
    assert_eq!(cost.value, Some(4.0), "(3 + 5) / 2 tasks with usage");
    assert!(cost.lower_bound, "one request of t2 has no recorded cost");
    assert_eq!((cost.coverage.known, cost.coverage.total), (1, 3));

    let load = ada.workload_now.value.as_ref().unwrap();
    assert_eq!((load.active, load.reviewing, load.completed), (1, 1, 3));
    assert_eq!((load.remaining_effort, load.unestimated_open), (3.0, 0));

    let bob = find(&rows.items, "Bob");
    assert_eq!(bob.tasks.completed.value, Some(0));
    assert_eq!(bob.tasks.cycle_time_seconds.value, None);
    assert_eq!(bob.review.first_time_acceptance_rate.value, None);
    assert_eq!(bob.cost_per_completed_task.value, None);
    assert_eq!(
        bob.blockers.blocked_task_seconds.value,
        Some(24.0 * 3600.0),
        "an open block runs until now"
    );
    let agent = bob.agent.value.as_ref().unwrap();
    assert_eq!(
        (
            agent.runs_started,
            agent.runs_failed,
            agent.tasks_reassigned_out
        ),
        (1, 1, 1)
    );
    assert_eq!(
        bob.agent_status_seconds.value, None,
        "no status event recorded for Bob's run"
    );
    let load = bob.workload_now.value.as_ref().unwrap();
    assert_eq!(
        (
            load.active,
            load.in_progress,
            load.blocked,
            load.overdue,
            load.unestimated_open
        ),
        (1, 1, 1, 1, 2)
    );

    let unassigned = rows
        .items
        .iter()
        .find(|r| r.key.group == GroupKind::Unassigned)
        .unwrap();
    assert_eq!(unassigned.workload_now.coverage.total, 1);
    assert_eq!(unassigned.employees, 0);
}

#[tokio::test]
async fn department_and_company_rollups_and_filters() {
    let t = team().await;
    let f = Filter::company(t.w.company);
    let depts =
        t.w.svc
            .workforce(&f, &march(), WorkforceGroup::Department, Page::default())
            .await
            .unwrap();
    let eng = find(&depts.items, "Engineering");
    assert_eq!(eng.key.id, Some(t.eng.to_string()));
    assert_eq!(eng.employees, 1);
    assert_eq!(eng.tasks.completed.value, Some(3));
    let none = depts
        .items
        .iter()
        .find(|r| r.key.group == GroupKind::Unassigned)
        .unwrap();
    assert_eq!(none.employees, 1, "Bob has no department");
    assert_eq!(
        none.workload_now.coverage.total, 3,
        "Bob's two tasks and the unassigned one"
    );

    let all =
        t.w.svc
            .workforce(&f, &march(), WorkforceGroup::Company, Page::default())
            .await
            .unwrap();
    assert_eq!(all.items.len(), 1);
    let c = &all.items[0];
    assert_eq!(c.key.group, GroupKind::Company);
    assert_eq!(c.employees, 2);
    assert_eq!(c.tasks.completed.value, Some(3));
    assert_eq!(c.blockers.blocked_task_seconds.value, Some(36.0 * 3600.0));
    let agent = c.agent.value.as_ref().unwrap();
    assert_eq!(
        (agent.runs_started, agent.runs_completed, agent.runs_failed),
        (2, 1, 1)
    );

    // Employee filter: only Bob, and only his facts.
    let only_bob = Filter {
        employee: Some(t.bob),
        ..f.clone()
    };
    let rows =
        t.w.svc
            .workforce(
                &only_bob,
                &march(),
                WorkforceGroup::Employee,
                Page::default(),
            )
            .await
            .unwrap();
    assert_eq!(rows.items.len(), 1);
    assert_eq!(rows.items[0].key.name.as_deref(), Some("Bob"));
    assert_eq!(
        rows.items[0]
            .agent
            .value
            .as_ref()
            .unwrap()
            .tool_calls_by_outcome
            .len(),
        0
    );

    // A range before anything happened: counts are zero, derived figures unknown.
    let before = crate::seed::range("2026-01-01T00:00:00Z", "2026-02-01T00:00:00Z");
    let rows =
        t.w.svc
            .workforce(&f, &before, WorkforceGroup::Employee, Page::default())
            .await
            .unwrap();
    let ada = find(&rows.items, "Ada");
    assert_eq!(ada.tasks.completed.value, Some(0));
    assert_eq!(ada.tasks.lead_time_seconds.value, None);
    assert_eq!(ada.cost_per_completed_task.value, None);

    // Paging.
    let page =
        t.w.svc
            .workforce(&f, &march(), WorkforceGroup::Employee, Page::new(1, 1))
            .await
            .unwrap();
    assert_eq!((page.items.len(), page.total), (1, 3));
}

/// A range after most of the history: rows before it still count as
/// coverage, and a block that began before it still runs into it, although
/// only the history of tasks with something in the range is read.
#[tokio::test]
async fn history_before_the_range_still_counts() {
    let t = team().await;
    let rows =
        t.w.svc
            .workforce(
                &Filter::company(t.w.company),
                &crate::seed::range("2026-03-20T00:00:00Z", "2026-03-21T00:00:00Z"),
                WorkforceGroup::Employee,
                Page::default(),
            )
            .await
            .unwrap();
    let bob = find(&rows.items, "Bob");
    // Stuck: blocked since 03-19 12:00, still blocked at "now" (03-20 12:00).
    assert_eq!(bob.blockers.blocked_task_seconds.value, Some(12.0 * 3600.0));
    assert_eq!(bob.blockers.tasks_blocked.value, Some(0));
    assert_eq!(bob.blockers.blocked_task_seconds.coverage.known, 2);
    let ada = find(&rows.items, "Ada");
    assert_eq!(ada.tasks.completed.value, Some(0));
    assert_eq!(ada.tasks.failures.value, Some(0));
    assert_eq!(ada.review.rework_transitions.value, Some(0));
    // t1 (4 rows) and t2 (11 rows), all before the range.
    assert_eq!(ada.review.rework_transitions.coverage.known, 15);
}
