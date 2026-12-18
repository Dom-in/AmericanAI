//! The overview section.

use super::*;

pub(super) async fn overview(ctx: &Ctx<'_>) -> AnalyticsResult<ReportSection> {
    let kind = SectionKind::Overview;
    let company = need(ctx.filter.company, "company", kind)?;
    let o = ctx.svc.overview(company, ctx.range).await?;
    let mut b = Builder::new(kind);
    b.ignored(ctx.filter, &[Dimension::Company], "the overview");

    b.say(say_completion(
        &format!("{} - all tasks", o.company_name),
        &o.completion,
    ));
    b.say(format!(
        "In the period {} task(s) were completed and {} failure(s) were recorded.",
        o.tasks_completed_in_range.value.unwrap_or(0),
        o.task_failures_in_range.value.unwrap_or(0)
    ));
    say_usage(&mut b, &o.usage);
    say_budget(&mut b, "Company budget this month", &o.budget);

    let mut t = Table::new("tiles", "Dashboard figures", &["metric", "value", "basis"]);
    let mut tile = |metric: &str, value: Cell, basis: String| {
        t.push(vec![Cell::text(metric), value, Cell::Text(basis)]);
    };
    let total_of = |m: &Measured<std::collections::BTreeMap<String, u64>>| {
        m.value
            .as_ref()
            .map_or(Cell::Unknown, |v| Cell::count(v.values().sum()))
    };
    tile(
        "employees",
        total_of(&o.employees),
        describe_basis("Employees", &o.employees),
    );
    tile(
        "projects",
        total_of(&o.projects_by_status),
        describe_basis("Projects", &o.projects_by_status),
    );
    if let Some(c) = &o.tasks.value {
        let basis = describe_basis("Tasks", &o.tasks);
        for (name, n) in [
            ("tasks", c.total),
            ("tasks completed", c.completed),
            ("tasks remaining", c.remaining),
            ("tasks in flight", c.in_flight),
            ("tasks blocked", c.blocked),
            ("tasks failed", c.failed),
            ("tasks overdue", c.overdue),
        ] {
            tile(name, Cell::count(n), basis.clone());
        }
    }
    let [pct, _] = completion_cells(&o.completion);
    tile(
        "completion",
        pct,
        describe_basis("Completion", &o.completion),
    );
    tile(
        "tasks completed in period",
        Cell::measured_count(&o.tasks_completed_in_range),
        describe_basis("Tasks completed", &o.tasks_completed_in_range),
    );
    tile(
        "task failures in period",
        Cell::measured_count(&o.task_failures_in_range),
        describe_basis("Task failures", &o.task_failures_in_range),
    );
    tile(
        "model requests in period",
        Cell::measured_count(&o.usage.requests),
        describe_basis("Requests", &o.usage.requests),
    );
    tile(
        "model cost in period (usd)",
        Cell::money(&o.usage.cost_usd),
        describe_basis("Cost", &o.usage.cost_usd),
    );
    tile(
        "spend this month (usd)",
        Cell::money(&o.budget.spend_usd),
        describe_basis("Month spend", &o.budget.spend_usd),
    );
    tile(
        "monthly budget (usd)",
        Cell::money(&o.budget.limit_usd),
        describe_basis("Budget", &o.budget.limit_usd),
    );
    if let Some(r) = &o.open_runs.value {
        let basis = describe_basis("Open runs", &o.open_runs);
        tile("open agent runs", Cell::count(r.total), basis.clone());
        tile("agent runs active", Cell::count(r.active), basis.clone());
        tile(
            "agent runs needing attention",
            Cell::count(r.needing_attention),
            basis,
        );
    }
    if let Some(a) = &o.accounts.value {
        let basis = describe_basis("Accounts", &o.accounts);
        tile("provider accounts", Cell::count(a.total), basis.clone());
        tile(
            "provider accounts usable now",
            Cell::count(a.usable_now),
            basis,
        );
    }
    tile(
        "approvals pending",
        Cell::measured_count(&o.pending_approvals),
        describe_basis("Pending approvals", &o.pending_approvals),
    );
    tile(
        "incidents in period",
        o.incidents
            .value
            .as_ref()
            .map_or(Cell::Unknown, |m| Cell::count(m.values().sum())),
        describe_basis("Incidents", &o.incidents),
    );
    b.tables.push(t);
    usage_notes(&mut b, &o.usage);
    b.note(
        "Model usage belongs to a company through the employee, or else the task, recorded on \
         the request; requests with neither are not part of any company's figures.",
    );
    b.finish(&o)
}

pub(super) fn say_budget(b: &mut Builder, label: &str, budget: &Budget) {
    match (budget.limit_usd.value, budget.spend_usd.value) {
        (None, _) => b.say(format!("{label}: no monthly limit has been set.")),
        (Some(limit), None) => b.say(format!(
            "{label}: limit {}; spend so far is unknown - {}.",
            format_money(limit),
            budget.spend_usd.unknown_reason().unwrap_or("not recorded")
        )),
        (Some(limit), Some(spend)) => {
            let at_least = if budget.spend_usd.lower_bound {
                "at least "
            } else {
                ""
            };
            let share = budget.fraction_used.value.map_or_else(String::new, |f| {
                format!(" ({at_least}{})", format_percent(f))
            });
            b.say(format!(
                "{label}: {at_least}{} of {} used{share}.",
                format_money(spend),
                format_money(limit)
            ));
            if budget.exceeded.value == Some(true) {
                b.say(format!("{label}: the limit has been reached."));
            }
        }
    }
    if budget.limit_usd.value.is_some() {
        b.say(say_projection(
            &format!("{label} - projected month-end spend"),
            &budget.projection,
        ));
    }
}
