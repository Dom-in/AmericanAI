//! The workforce and departments sections.

use super::*;

pub(super) fn workforce_row(r: &WorkforceRow) -> Vec<Cell> {
    let name = match (&r.key.name, &r.key.id, r.key.group) {
        (Some(n), _, _) => n.clone(),
        (None, Some(id), _) => format!("(unknown record {id})"),
        (None, None, GroupKind::Company) => "(all)".to_string(),
        (None, None, _) => "(unassigned)".to_string(),
    };
    let agent = r.agent.value.clone().unwrap_or_default();
    let tool_total: u64 = agent.tool_calls_by_outcome.values().sum();
    let tool_errors: u64 = ["error", "timeout"]
        .iter()
        .filter_map(|k| agent.tool_calls_by_outcome.get(*k))
        .sum();
    let workload = r.workload_now.value.clone().unwrap_or_default();
    vec![
        Cell::Text(name),
        Cell::count(r.employees),
        Cell::measured_count(&r.tasks.completed),
        Cell::measured_count(&r.tasks.failures),
        Cell::measured_count(&r.tasks.in_review_now),
        Cell::duration(dist_cell(&r.tasks.cycle_time_seconds, |d| d.p50)),
        Cell::duration(dist_cell(&r.tasks.cycle_time_seconds, |d| d.p90)),
        Cell::duration(dist_cell(&r.tasks.lead_time_seconds, |d| d.p50)),
        Cell::percent(&r.review.first_time_acceptance_rate),
        Cell::measured_count(&r.review.rework_transitions),
        Cell::measured_count(&r.blockers.tasks_blocked),
        Cell::duration(r.blockers.blocked_task_seconds.value),
        Cell::measured_count(&r.blockers.blockers_raised),
        Cell::count(agent.runs_started),
        Cell::count(agent.runs_completed),
        Cell::count(agent.runs_failed),
        Cell::count(agent.steps),
        Cell::count(tool_total),
        Cell::count(tool_errors),
        Cell::count(
            agent
                .tool_executions_by_status
                .get("uncertain")
                .copied()
                .unwrap_or(0),
        ),
        Cell::count(agent.handovers_written.values().sum()),
        Cell::money(&r.cost_per_completed_task),
        Cell::Bool(r.cost_per_completed_task.lower_bound),
        Cell::count(workload.active),
        Cell::count(workload.overdue),
    ]
}

pub(super) async fn workforce(
    ctx: &Ctx<'_>,
    group: WorkforceGroup,
    kind: SectionKind,
) -> AnalyticsResult<ReportSection> {
    let mut b = Builder::new(kind);
    b.ignored(ctx.filter, &WORKFORCE_DIMENSIONS, "workforce figures");
    let rows = ctx
        .svc
        .workforce(ctx.filter, ctx.range, group, Page::first(TABLE_LIMIT))
        .await?;
    let first = match group {
        WorkforceGroup::Employee => "employee",
        WorkforceGroup::Department => "department",
        WorkforceGroup::Company => "scope",
    };
    let mut t = Table::new(
        "figures",
        match group {
            WorkforceGroup::Employee => "Figures per employee",
            WorkforceGroup::Department => "Figures per department",
            WorkforceGroup::Company => "Figures",
        },
        &[
            first,
            "employees",
            "tasks_completed",
            "task_failures",
            "in_review_now",
            "cycle_time_p50",
            "cycle_time_p90",
            "lead_time_p50",
            "first_time_acceptance",
            "rework_transitions",
            "tasks_blocked",
            "blocked_time",
            "blockers_raised",
            "runs_started",
            "runs_completed",
            "runs_failed",
            "steps",
            "tool_calls",
            "tool_errors",
            "uncertain_tool_executions",
            "handovers_written",
            "cost_per_completed_task_usd",
            "cost_is_lower_bound",
            "active_tasks_now",
            "overdue_tasks_now",
        ],
    );
    let mut completed = 0u64;
    for r in &rows.items {
        completed += r.tasks.completed.value.unwrap_or(0);
        t.push(workforce_row(r));
    }
    b.tables.push(t);
    b.say(format!(
        "{} {first} row(s); {completed} task(s) were completed in the period by the rows shown.",
        rows.items.len()
    ));
    if rows.total > rows.items.len() as u64 {
        b.note(format!(
            "Showing {} of {} rows.",
            rows.items.len(),
            rows.total
        ));
    }
    b.note("No composite productivity score is computed; the components are shown side by side.");
    b.note(
        "Tasks are attributed to their current assignee: who owned a task at the time of a past \
         status change is not recorded.",
    );
    b.note(
        "First-time acceptance = of the tasks completed in the period that entered reviewing or \
         testing at least once, the share never sent back to in_progress.",
    );
    b.note(
        "Cycle time = started_at to completed_at; lead time = created_at to completed_at; both \
         over tasks completed in the period, nearest-rank percentiles.",
    );
    b.note(
        "Cost per completed task = recorded model cost of the completed tasks / completed tasks \
         with at least one usage record; a lower bound when a request has no recorded cost.",
    );
    if let Some(r) = rows.items.first() {
        b.basis("Agent status time (first row)", &r.agent_status_seconds);
        b.basis(
            "Cost per completed task (first row)",
            &r.cost_per_completed_task,
        );
    }
    b.finish(&rows)
}
