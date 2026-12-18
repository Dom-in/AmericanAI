//! The usage and spend sections.

use super::*;

pub(super) async fn usage(ctx: &Ctx<'_>) -> AnalyticsResult<ReportSection> {
    let mut b = Builder::new(SectionKind::Usage);
    let totals = ctx.svc.usage_totals(ctx.filter, ctx.range).await?;
    say_usage(&mut b, &totals);
    usage_notes(&mut b, &totals);

    let page = Page::first(TABLE_LIMIT);
    let by_model = ctx
        .svc
        .usage_breakdown(ctx.filter, ctx.range, UsageGroup::AccountModel, page)
        .await?;
    let mut t = Table::new(
        "by_model",
        "Usage by account and model",
        &usage_columns("account / model"),
    );
    for r in &by_model.items {
        t.push(usage_cells(row_label(r, "(unknown)"), &r.figures));
    }
    b.tables.push(t);

    let by_employee = ctx
        .svc
        .usage_breakdown(ctx.filter, ctx.range, UsageGroup::Employee, page)
        .await?;
    let mut t = Table::new(
        "by_employee",
        "Usage by employee",
        &usage_columns("employee"),
    );
    for r in &by_employee.items {
        t.push(usage_cells(
            row_label(r, "(no employee recorded)"),
            &r.figures,
        ));
    }
    b.tables.push(t);
    for (name, list) in [("by model", &by_model), ("by employee", &by_employee)] {
        if list.total > list.items.len() as u64 {
            b.note(format!(
                "The usage table {name} shows the {} busiest of {} groups.",
                list.items.len(),
                list.total
            ));
        }
    }

    let series = ctx
        .svc
        .usage_series(ctx.filter, ctx.range, ctx.bucket)
        .await?;
    let mut t = Table::new("over_time", "Usage over time", &usage_columns("bucket"));
    for p in &series {
        t.push(usage_cells(Cell::text(p.bucket.key.clone()), &p.figures));
    }
    b.tables.push(t);
    b.note(format!(
        "Time buckets are {:?} buckets at UTC{}; weeks start on Monday.",
        ctx.bucket,
        ctx.range.offset.label()
    ));

    #[derive(Serialize)]
    struct Data<'a> {
        totals: &'a UsageFigures,
        by_model: &'a [UsageRow],
        by_employee: &'a [UsageRow],
        series: &'a [crate::resources::usage::UsagePoint],
    }
    b.finish(&Data {
        totals: &totals,
        by_model: &by_model.items,
        by_employee: &by_employee.items,
        series: &series,
    })
}

pub(super) fn budget_row(label: &str, provider: Cell, budget: &Budget) -> Vec<Cell> {
    let p = &budget.projection;
    vec![
        Cell::text(label),
        provider,
        Cell::money(&budget.limit_usd),
        Cell::money(&budget.spend_usd),
        Cell::Bool(budget.spend_usd.lower_bound),
        Cell::coverage(&budget.spend_usd),
        Cell::percent(&budget.fraction_used),
        budget.exceeded.value.map_or(Cell::Unknown, Cell::Bool),
        p.value.map_or(Cell::Unknown, Cell::Money),
        p.low.map_or(Cell::Unknown, Cell::Money),
        p.high.map_or(Cell::Unknown, Cell::Money),
        Cell::Text(p.withheld.clone().unwrap_or_else(|| p.method.clone())),
    ]
}

pub(super) async fn spend(ctx: &Ctx<'_>) -> AnalyticsResult<ReportSection> {
    let mut b = Builder::new(SectionKind::Spend);
    let accounts = ctx.svc.account_resources(ctx.filter, ctx.range).await?;
    let company_budget = match ctx.filter.company {
        Some(c) => Some(ctx.svc.company_budget(c, ctx.range.offset).await?),
        None => None,
    };
    let mut t = Table::new(
        "budgets",
        "Spend this calendar month against user-set limits",
        &[
            "scope",
            "provider",
            "monthly_limit_usd",
            "spend_usd",
            "spend_is_lower_bound",
            "spend_coverage",
            "fraction_used",
            "limit_reached",
            "projected_month_end_usd",
            "projection_low_usd",
            "projection_high_usd",
            "projection_method_or_reason_withheld",
        ],
    );
    if let Some(cb) = &company_budget {
        t.push(budget_row("company budget", Cell::text("(all)"), cb));
        say_budget(&mut b, "Company budget this month", cb);
    }
    for a in &accounts {
        t.push(budget_row(
            &a.display_name,
            Cell::text(a.provider.clone()),
            &a.budget,
        ));
        if a.budget.limit_usd.value.is_some() {
            say_budget(
                &mut b,
                &format!("Account \"{}\" this month", a.display_name),
                &a.budget,
            );
        }
    }
    if accounts.is_empty() {
        b.say("No provider account is connected.");
    } else if accounts.iter().all(|a| a.budget.limit_usd.value.is_none()) {
        b.say("No account has a monthly limit set, so there is nothing to compare spend against.");
    }
    b.tables.push(t);
    b.note(
        "Limits are the values the user entered. Month-end figures are projections by the stated \
         method and are withheld below the stated minimum of data.",
    );
    b.note(format!(
        "Remaining provider quota: unknown - {LIMITS_UNKNOWN_REASON}."
    ));
    b.note(
        "Account spend covers every request on the account in the calendar month, whatever the \
         report's other filters.",
    );

    #[derive(Serialize)]
    struct Data<'a> {
        company: &'a Option<Budget>,
        accounts: Vec<(&'a str, &'a Budget)>,
    }
    b.finish(&Data {
        company: &company_budget,
        accounts: accounts
            .iter()
            .map(|a| (a.account_id.as_str(), &a.budget))
            .collect(),
    })
}
