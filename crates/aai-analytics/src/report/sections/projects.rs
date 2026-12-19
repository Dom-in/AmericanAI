//! The projects and project detail sections.

use super::*;

pub(super) async fn projects(ctx: &Ctx<'_>) -> AnalyticsResult<ReportSection> {
    let kind = SectionKind::Projects;
    let company = need(ctx.filter.company, "company", kind)?;
    let mut b = Builder::new(kind);
    b.ignored(ctx.filter, &[Dimension::Company], "the project list");
    let list = ctx
        .svc
        .project_summaries(company, Page::first(TABLE_LIMIT), ctx.range.offset)
        .await?;
    let mut t = Table::new(
        "projects",
        "Projects",
        &[
            "project",
            "status",
            "tasks",
            "completed",
            "remaining",
            "percent_complete",
            "progress_basis",
            "cost_to_date_usd",
            "cost_is_lower_bound",
            "risk",
            "findings",
            "top_finding",
        ],
    );
    let mut with_findings = 0;
    for p in &list.items {
        let counts = p.counts.value.clone().unwrap_or_default();
        let [pct, basis] = completion_cells(&p.completion);
        if p.findings > 0 {
            with_findings += 1;
        }
        t.push(vec![
            Cell::text(p.name.clone()),
            Cell::text(p.status.clone()),
            Cell::count(counts.total),
            Cell::count(counts.completed),
            Cell::count(counts.remaining),
            pct,
            basis,
            Cell::money(&p.cost_to_date_usd),
            Cell::Bool(p.cost_to_date_usd.lower_bound),
            Cell::Text(format!("{:?}", p.risk_status)),
            Cell::count(p.findings),
            Cell::opt_text(p.top_finding.clone()),
        ]);
    }
    b.tables.push(t);
    b.say(format!(
        "{} project(s); a risk rule fired for {with_findings} of the {} shown.",
        list.total,
        list.items.len()
    ));
    b.note(
        "Progress is computed from task state only. A project without tasks has no percentage; \
         cancelled tasks are left out; a task with live subtasks is represented by them.",
    );
    b.note(
        "Risk is rule-based: each finding names the rule and the record that shows it. \
         \"NoRuleFired\" means only that none of the documented rules matched.",
    );
    b.finish(&list)
}

pub(super) async fn project_detail(ctx: &Ctx<'_>) -> AnalyticsResult<ReportSection> {
    let kind = SectionKind::ProjectDetail;
    let project = need(ctx.filter.project, "project", kind)?;
    let mut b = Builder::new(kind);
    let p = ctx.svc.project_report(project, ctx.range.offset).await?;
    let burn = ctx.svc.burn_chart(project, ctx.range, ctx.bucket).await?;

    b.say(say_completion(
        &format!("\"{}\" ({})", p.name, p.status),
        &p.completion,
    ));
    b.say(say_money(
        "Recorded model cost to date",
        &p.usage_to_date.cost_usd,
    ));
    match p.risk.findings.len() {
        0 => b.say(format!(
            "Risk: {:?} - none of the documented rules matched.",
            p.risk.status
        )),
        n => b.say(format!(
            "Risk: {:?} - {n} finding(s), listed below.",
            p.risk.status
        )),
    }
    b.say(say_projection(
        "Weeks until the remaining tasks are completed",
        &p.forecast,
    ));

    let counts = p.counts.value.clone().unwrap_or_default();
    let mut t = Table::new("tasks_by_status", "Tasks by status", &["status", "tasks"]);
    for (status, n) in &counts.by_status {
        t.push(vec![Cell::text(status.clone()), Cell::count(*n)]);
    }
    b.tables.push(t);

    let mut t = Table::new(
        "milestones",
        "Milestones",
        &[
            "milestone",
            "due",
            "reached",
            "overdue",
            "tasks",
            "completed",
            "percent_complete",
        ],
    );
    for m in &p.milestones {
        let c = m.counts.value.clone().unwrap_or_default();
        let [pct, _] = completion_cells(&m.completion);
        t.push(vec![
            Cell::text(m.name.clone()),
            Cell::time(m.due_date),
            Cell::time(m.reached_at),
            Cell::Bool(m.overdue),
            Cell::count(c.total),
            Cell::count(c.completed),
            pct,
        ]);
    }
    b.tables.push(t);

    let mut t = Table::new("risks", "Risk findings", &["rule", "severity", "finding"]);
    for f in &p.risk.findings {
        t.push(vec![
            Cell::text(f.rule.code()),
            Cell::Text(format!("{:?}", f.severity).to_lowercase()),
            Cell::text(f.message.clone()),
        ]);
    }
    b.tables.push(t);
    for n in &p.risk.not_evaluated {
        b.note(format!("Rule not evaluated - {n}."));
    }

    let mut t = Table::new(
        "throughput",
        "Tasks completed per week",
        &["week_starting", "completed", "week_in_progress"],
    );
    for w in &p.throughput {
        t.push(vec![
            Cell::text(w.week.key.clone()),
            Cell::count(w.completed),
            Cell::Bool(w.partial),
        ]);
    }
    b.tables.push(t);

    let mut t = Table::new(
        "burn",
        "Burn-up and burn-down (tasks)",
        &[
            "bucket",
            "scope",
            "completed",
            "remaining",
            "bucket_in_progress",
        ],
    );
    for pt in &burn.points {
        t.push(vec![
            Cell::text(pt.bucket.key.clone()),
            Cell::count(pt.scope),
            Cell::count(pt.completed),
            Cell::count(pt.remaining),
            Cell::Bool(pt.partial),
        ]);
    }
    b.tables.push(t);

    b.basis("Completion", &p.completion);
    b.basis("Cost to date", &p.usage_to_date.cost_usd);
    b.basis("Tasks without any usage record", &p.tasks_without_usage);
    b.note(
        "Burn chart: scope = tasks created and not cancelled by the end of the bucket, completed \
         = tasks completed by then; counted in tasks, parent tasks included.",
    );
    if burn.cancelled_without_time > 0 {
        b.note(format!(
            "{} cancelled task(s) have no recorded cancellation time and are left out of the burn chart.",
            burn.cancelled_without_time
        ));
    }
    if p.forecast.value.is_some() {
        b.note(format!("Forecast method: {}.", p.forecast.method));
    }

    #[derive(Serialize)]
    struct Data<'a> {
        project: &'a crate::projects::ProjectReport,
        burn: &'a crate::projects::BurnChart,
    }
    b.finish(&Data {
        project: &p,
        burn: &burn,
    })
}
