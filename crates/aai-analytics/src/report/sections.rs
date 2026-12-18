//! Builders for each report section: query, tabulate, and template the
//! narrative from the figures. A sentence is only emitted for a figure that
//! exists; an unknown figure is reported as unknown with its reason.

use super::table::{Cell, Table, format_duration, format_money, format_percent};
use super::{ReportSection, SectionKind};
use crate::activity::{ACTIVITY_DIMENSIONS, HANDOVER_DIMENSIONS, RECOVERY_DIMENSIONS};
use crate::error::{AnalyticsError, AnalyticsResult};
use crate::filter::{Dimension, Filter, Page};
use crate::measured::{Basis, Measured};
use crate::projection::Projection;
use crate::projects::{Completion, ProgressBasis};
use crate::range::{Bucket, TimeRange};
use crate::resources::health::{LIMITS_UNKNOWN_REASON, recording_gaps};
use crate::resources::spend::Budget;
use crate::resources::usage::{UsageFigures, UsageGroup, UsageRow};
use crate::resources::{QUALITY_DIMENSIONS, SWITCH_DIMENSIONS, SwitchKind};
use crate::service::AnalyticsService;
use crate::stats::Distribution;
use crate::workforce::{GroupKind, WORKFORCE_DIMENSIONS, WorkforceGroup, WorkforceRow};
use serde::Serialize;

/// Rows shown per table in a report. Longer lists say that they were cut.
const TABLE_LIMIT: u32 = 200;

pub(super) struct Ctx<'a> {
    pub svc: &'a AnalyticsService,
    pub filter: &'a Filter,
    pub range: &'a TimeRange,
    pub bucket: Bucket,
}

struct Builder {
    kind: SectionKind,
    narrative: Vec<String>,
    tables: Vec<Table>,
    notes: Vec<String>,
}

impl Builder {
    fn new(kind: SectionKind) -> Self {
        Self {
            kind,
            narrative: Vec::new(),
            tables: Vec::new(),
            notes: Vec::new(),
        }
    }

    fn say(&mut self, sentence: impl Into<String>) {
        self.narrative.push(sentence.into());
    }

    fn note(&mut self, note: impl Into<String>) {
        let note = note.into();
        if !self.notes.contains(&note) {
            self.notes.push(note);
        }
    }

    /// Record how a figure was obtained.
    fn basis<T>(&mut self, label: &str, m: &Measured<T>) {
        self.note(describe_basis(label, m));
    }

    /// Say which filter dimensions this section could not apply.
    fn ignored(&mut self, filter: &Filter, supported: &[Dimension], what: &str) {
        let ignored = filter.ignored_by(supported);
        if !ignored.is_empty() {
            let names: Vec<&str> = ignored.iter().map(|d| d.label()).collect();
            self.note(format!(
                "The {} filter does not apply to {what} and was not used there.",
                names.join(", ")
            ));
        }
    }

    fn finish(self, data: &impl Serialize) -> AnalyticsResult<ReportSection> {
        Ok(ReportSection {
            kind: self.kind,
            title: self.kind.title().to_string(),
            narrative: self.narrative,
            tables: self.tables,
            notes: self.notes,
            data: serde_json::to_value(data)?,
        })
    }
}

fn describe_basis<T>(label: &str, m: &Measured<T>) -> String {
    let how = match &m.basis {
        Basis::ProviderReported => "reported by the provider".to_string(),
        Basis::Computed { records } => format!("computed from {records} record(s)"),
        Basis::UserEntered => "entered by the user".to_string(),
        Basis::Unknown { reason } => return format!("{label}: unknown - {reason}."),
    };
    let bound = if m.lower_bound {
        "; a lower bound, not a total"
    } else {
        ""
    };
    format!("{label}: {how}; {}{bound}.", m.coverage.describe())
}

/// "Recorded cost: at least $12.34 (known for 41 of 57 requests)."
fn say_money(label: &str, m: &Measured<f64>) -> String {
    match (m.value, m.unknown_reason()) {
        (Some(v), _) if m.lower_bound => format!(
            "{label}: at least {} - a lower bound, because the value is {}.",
            format_money(v),
            m.coverage.describe()
        ),
        (Some(v), _) => format!("{label}: {} ({}).", format_money(v), m.coverage.describe()),
        (None, Some(reason)) => format!("{label}: unknown - {reason}."),
        (None, None) => format!("{label}: unknown."),
    }
}

fn completion_cells(c: &Measured<Completion>) -> [Cell; 2] {
    match &c.value {
        Some(c) => [
            Cell::Percent(c.percent / 100.0),
            Cell::text(basis_label(c.basis)),
        ],
        None => [Cell::Unknown, Cell::Unknown],
    }
}

fn basis_label(b: ProgressBasis) -> &'static str {
    match b {
        ProgressBasis::Effort => "effort-weighted",
        ProgressBasis::TaskCount => "task count",
    }
}

fn say_completion(subject: &str, c: &Measured<Completion>) -> String {
    match (&c.value, c.unknown_reason()) {
        (Some(v), _) => format!(
            "{subject}: {} complete ({} of {} by {}).",
            format_percent(v.percent / 100.0),
            trim(v.done),
            trim(v.total),
            basis_label(v.basis)
        ),
        (None, reason) => format!(
            "{subject}: no completion percentage - {}.",
            reason.unwrap_or("nothing to measure")
        ),
    }
}

fn trim(n: f64) -> String {
    if n.fract() == 0.0 {
        format!("{n:.0}")
    } else {
        format!("{n:.2}")
    }
}

fn say_projection(label: &str, p: &Projection) -> String {
    let fmt = |v: f64| {
        if p.unit == "usd" {
            format_money(v)
        } else {
            format!("{v:.1} {}", p.unit)
        }
    };
    match (p.value, &p.withheld) {
        (Some(v), _) => {
            let range = match (p.low, p.high) {
                (Some(lo), Some(hi)) => format!(", range {} to {}", fmt(lo), fmt(hi)),
                (Some(lo), None) => format!(", range from {} with no upper bound", fmt(lo)),
                _ => String::new(),
            };
            let bound = if p.inputs_are_lower_bound {
                " It is built on a lower bound and understates."
            } else {
                ""
            };
            format!(
                "{label}: {}{range}. This is a projection, not a measurement (method: {}; {} complete period(s) observed).{bound}",
                fmt(v),
                p.method,
                p.samples
            )
        }
        (None, Some(why)) => format!("{label}: no projection - {why}."),
        (None, None) => format!("{label}: no projection - the observed rate is zero."),
    }
}

fn usage_columns(first: &str) -> Vec<&str> {
    vec![
        first,
        "requests",
        "failed",
        "error_rate",
        "input_tokens",
        "output_tokens",
        "cost_usd",
        "cost_is_lower_bound",
        "cost_coverage",
        "local_model_requests",
    ]
}

fn usage_cells(label: Cell, f: &UsageFigures) -> Vec<Cell> {
    vec![
        label,
        Cell::measured_count(&f.requests),
        Cell::measured_count(&f.failed),
        Cell::percent(&f.error_rate),
        Cell::measured_count(&f.input_tokens),
        Cell::measured_count(&f.output_tokens),
        Cell::money(&f.cost_usd),
        Cell::Bool(f.cost_usd.lower_bound),
        Cell::coverage(&f.cost_usd),
        Cell::measured_count(&f.local_requests),
    ]
}

fn row_label(r: &UsageRow, none: &str) -> Cell {
    let base = r
        .label
        .clone()
        .or_else(|| r.key.clone())
        .unwrap_or_else(|| none.to_string());
    match &r.model {
        Some(m) => Cell::Text(format!("{base} / {m}")),
        None => Cell::Text(base),
    }
}

fn usage_notes(b: &mut Builder, f: &UsageFigures) {
    b.basis("Requests", &f.requests);
    b.basis("Input tokens", &f.input_tokens);
    b.basis("Output tokens", &f.output_tokens);
    b.basis("Cost", &f.cost_usd);
    if f.local_requests.value.unwrap_or(0) > 0 {
        b.note(format!(
            "{} request(s) went to local models and are recorded with no API cost. Hardware and \
             electricity are not tracked, so this is not a statement that they were free.",
            f.local_requests.value.unwrap_or(0)
        ));
    }
}

fn say_usage(b: &mut Builder, f: &UsageFigures) {
    let requests = f.requests.value.unwrap_or(0);
    if requests == 0 {
        b.say("No model requests were recorded in this selection.");
        return;
    }
    let failed = f.failed.value.unwrap_or(0);
    let rate = f
        .error_rate
        .value
        .map_or_else(String::new, |r| format!(" ({})", format_percent(r)));
    b.say(format!(
        "{requests} model request(s) were recorded; {failed} failed{rate}."
    ));
    b.say(say_money("Recorded cost", &f.cost_usd));
}

pub(super) async fn build(ctx: &Ctx<'_>, kind: SectionKind) -> AnalyticsResult<ReportSection> {
    match kind {
        SectionKind::Overview => overview(ctx).await,
        SectionKind::Usage => usage(ctx).await,
        SectionKind::Spend => spend(ctx).await,
        SectionKind::ModelReliability => model_reliability(ctx).await,
        SectionKind::Workforce => workforce(ctx, WorkforceGroup::Employee, kind).await,
        SectionKind::Departments => workforce(ctx, WorkforceGroup::Department, kind).await,
        SectionKind::Projects => projects(ctx).await,
        SectionKind::ProjectDetail => project_detail(ctx).await,
        SectionKind::Activity => activity(ctx).await,
        SectionKind::Incidents => incidents(ctx).await,
        SectionKind::Reliability => reliability(ctx).await,
    }
}

fn need<T>(value: Option<T>, what: &str, kind: SectionKind) -> AnalyticsResult<T> {
    value.ok_or_else(|| {
        AnalyticsError::invalid(format!(
            "the \"{}\" section needs a {what} filter",
            kind.title()
        ))
    })
}

async fn overview(ctx: &Ctx<'_>) -> AnalyticsResult<ReportSection> {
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

fn say_budget(b: &mut Builder, label: &str, budget: &Budget) {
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

async fn usage(ctx: &Ctx<'_>) -> AnalyticsResult<ReportSection> {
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

fn budget_row(label: &str, provider: Cell, budget: &Budget) -> Vec<Cell> {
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

async fn spend(ctx: &Ctx<'_>) -> AnalyticsResult<ReportSection> {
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

fn dist_cell(d: &Measured<Distribution>, pick: impl Fn(&Distribution) -> f64) -> Option<f64> {
    d.value.as_ref().map(pick)
}

async fn model_reliability(ctx: &Ctx<'_>) -> AnalyticsResult<ReportSection> {
    let mut b = Builder::new(SectionKind::ModelReliability);
    let accounts = ctx.svc.account_resources(ctx.filter, ctx.range).await?;
    let errors = ctx.svc.error_breakdown(ctx.filter, ctx.range).await?;
    let latency = ctx.svc.latency(ctx.filter, ctx.range).await?;
    let switches = ctx.svc.switches(ctx.filter, ctx.range).await?;
    let quality = ctx.svc.model_quality(ctx.filter).await?;
    b.ignored(
        ctx.filter,
        &SWITCH_DIMENSIONS,
        "fallbacks and model switches",
    );
    b.ignored(ctx.filter, &QUALITY_DIMENSIONS, "router statistics");

    match (errors.requests.value.unwrap_or(0), errors.error_rate.value) {
        (0, _) | (_, None) => b.say("No model requests were recorded in this selection."),
        (n, Some(rate)) => b.say(format!(
            "{} of {n} request(s) failed ({}).",
            errors.failed.value.unwrap_or(0),
            format_percent(rate)
        )),
    }
    match &latency.value {
        Some(d) => b.say(format!(
            "Latency of successful requests: median {:.0} ms, 95th percentile {:.0} ms, 99th percentile {:.0} ms ({} requests).",
            d.p50, d.p95, d.p99, d.count
        )),
        None => b.say("Latency: unknown - no successful request was recorded."),
    }
    b.say(format!(
        "{} fallback(s) and {} model switch(es) were recorded.",
        switches.fallbacks.value.unwrap_or(0),
        switches.model_switches.value.unwrap_or(0)
    ));

    let mut t = Table::new(
        "accounts",
        "Accounts",
        &[
            "account",
            "provider",
            "health_now",
            "usable_now",
            "requests",
            "error_rate",
            "latency_p50_ms",
            "latency_p95_ms",
            "latency_p99_ms",
            "time_unavailable",
            "unavailable_is_lower_bound",
            "cooldowns",
            "rate_limited_requests",
            "quota_exhausted_requests",
            "provider_quota_remaining",
        ],
    );
    for a in &accounts {
        t.push(vec![
            Cell::text(a.display_name.clone()),
            Cell::text(a.provider.clone()),
            Cell::text(a.health.status.clone()),
            Cell::Bool(a.health.usable_now),
            Cell::measured_count(&a.usage.requests),
            Cell::percent(&a.usage.error_rate),
            Cell::number(dist_cell(&a.latency_ms, |d| d.p50)),
            Cell::number(dist_cell(&a.latency_ms, |d| d.p95)),
            Cell::number(dist_cell(&a.latency_ms, |d| d.p99)),
            Cell::duration(a.availability.unavailable_seconds.value),
            Cell::Bool(a.availability.unavailable_seconds.lower_bound),
            Cell::measured_count(&a.availability.cooldowns),
            Cell::measured_count(&a.limits.rate_limited_requests),
            Cell::measured_count(&a.limits.quota_exhausted_requests),
            Cell::Unknown,
        ]);
        b.basis(
            &format!("Time unavailable, \"{}\"", a.display_name),
            &a.availability.unavailable_seconds,
        );
    }
    b.tables.push(t);

    let mut t = Table::new(
        "errors",
        "Failures by recorded error kind",
        &[
            "error_kind",
            "failure_class",
            "count",
            "share_of_requests",
            "last_seen",
        ],
    );
    for e in &errors.by_kind {
        t.push(vec![
            Cell::text(
                e.kind
                    .clone()
                    .unwrap_or_else(|| "(none recorded)".to_string()),
            ),
            Cell::text(e.class.label()),
            Cell::count(e.count),
            Cell::percent(&e.rate),
            Cell::time(e.last_at),
        ]);
    }
    b.tables.push(t);

    let mut t = Table::new(
        "switches",
        "Fallbacks and model switches by reason",
        &["kind", "reason", "count"],
    );
    for r in &switches.by_reason {
        t.push(vec![
            Cell::text(match r.kind {
                SwitchKind::Fallback => "fallback",
                SwitchKind::ModelSwitch => "model switch",
            }),
            Cell::text(
                r.reason
                    .clone()
                    .unwrap_or_else(|| "(none recorded)".to_string()),
            ),
            Cell::count(r.count),
        ]);
    }
    b.tables.push(t);

    let mut t = Table::new(
        "router_stats",
        "Router statistics per model and kind of work (all time, not limited to the period)",
        &[
            "account_id",
            "model",
            "task_kind",
            "requests",
            "success_rate",
            "mean_latency_ms",
            "verification_pass_rate",
            "known_cost_usd_lower_bound",
        ],
    );
    for q in quality.iter().take(TABLE_LIMIT as usize) {
        t.push(vec![
            Cell::text(q.account_id.clone()),
            Cell::text(q.model_id.clone()),
            Cell::text(q.task_kind.clone()),
            Cell::measured_count(&q.requests),
            Cell::percent(&q.success_rate),
            Cell::number(q.mean_latency_ms.value),
            Cell::percent(&q.verification_pass_rate),
            Cell::money(&q.known_cost_usd),
        ]);
    }
    b.tables.push(t);

    b.basis("Error rate", &errors.error_rate);
    b.basis("Latency", &latency);
    b.basis("Fallbacks", &switches.fallbacks);
    if switches.excluded_unattributed > 0 {
        b.note(format!(
            "{} fallback/switch event(s) carry no employee and could not be matched to the \
             company, department or employee filter.",
            switches.excluded_unattributed
        ));
    }
    b.note(
        "Latency percentiles use the nearest-rank method over successful requests: each is a \
         duration that was actually recorded.",
    );
    b.note(format!(
        "Provider limits and remaining quota: unknown - {LIMITS_UNKNOWN_REASON}."
    ));
    for gap in recording_gaps() {
        b.note(format!(
            "To make provider limits known, the gateway would need to record: {gap}."
        ));
    }

    #[derive(Serialize)]
    struct Data<'a> {
        accounts: &'a [crate::resources::AccountResources],
        errors: &'a crate::resources::usage::ErrorBreakdown,
        latency_ms: &'a Measured<Distribution>,
        switches: &'a crate::resources::SwitchSummary,
        router_stats: &'a [crate::resources::ModelQuality],
    }
    b.finish(&Data {
        accounts: &accounts,
        errors: &errors,
        latency_ms: &latency,
        switches: &switches,
        router_stats: &quality,
    })
}

fn workforce_row(r: &WorkforceRow) -> Vec<Cell> {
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

async fn workforce(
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

async fn projects(ctx: &Ctx<'_>) -> AnalyticsResult<ReportSection> {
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

async fn project_detail(ctx: &Ctx<'_>) -> AnalyticsResult<ReportSection> {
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

async fn activity(ctx: &Ctx<'_>) -> AnalyticsResult<ReportSection> {
    let mut b = Builder::new(SectionKind::Activity);
    b.ignored(ctx.filter, &ACTIVITY_DIMENSIONS, "the activity log");
    let a = ctx
        .svc
        .activity_series(ctx.filter, ctx.range, ctx.bucket)
        .await?;
    b.say(format!(
        "{} event(s) of {} kind(s) were recorded.",
        a.total.value.unwrap_or(0),
        a.totals_by_kind.len()
    ));
    let mut t = Table::new("by_kind", "Events by kind", &["event_kind", "count"]);
    let mut kinds: Vec<(&String, &u64)> = a.totals_by_kind.iter().collect();
    kinds.sort_by(|x, y| y.1.cmp(x.1).then_with(|| x.0.cmp(y.0)));
    for (kind, n) in kinds {
        t.push(vec![Cell::text(kind.clone()), Cell::count(*n)]);
    }
    b.tables.push(t);
    let mut t = Table::new("over_time", "Events over time", &["bucket", "events"]);
    for p in &a.points {
        t.push(vec![Cell::text(p.bucket.key.clone()), Cell::count(p.total)]);
    }
    b.tables.push(t);
    b.basis("Events", &a.total);
    if ctx.filter.company.is_some() || ctx.filter.employee.is_some() {
        b.note(
            "With a company or employee filter only events that carry that id are counted; \
             account, model-request and emergency-stop events carry neither.",
        );
    }
    b.finish(&a)
}

async fn incidents(ctx: &Ctx<'_>) -> AnalyticsResult<ReportSection> {
    let mut b = Builder::new(SectionKind::Incidents);
    b.ignored(ctx.filter, &ACTIVITY_DIMENSIONS, "the incident list");
    let list = ctx
        .svc
        .incidents(ctx.filter, ctx.range, Page::first(TABLE_LIMIT))
        .await?;
    if list.page.total == 0 {
        b.say("No incident was recorded in the period.");
    } else {
        let parts: Vec<String> = list
            .by_kind
            .iter()
            .map(|(k, n)| format!("{n} x {}", k.label()))
            .collect();
        b.say(format!(
            "{} incident(s) were recorded: {}.",
            list.page.total,
            parts.join(", ")
        ));
    }
    let mut t = Table::new(
        "incidents",
        "Incidents, newest first",
        &[
            "at",
            "kind",
            "summary",
            "detail",
            "employee_id",
            "task_id",
            "account_id",
        ],
    );
    for i in &list.page.items {
        t.push(vec![
            Cell::Time(i.at),
            Cell::text(i.kind.label()),
            Cell::text(i.summary.clone()),
            Cell::opt_text(i.detail.clone()),
            Cell::opt_text(i.employee_id.clone()),
            Cell::opt_text(i.task_id.clone()),
            Cell::opt_text(i.account_id.clone()),
        ]);
    }
    b.tables.push(t);
    if list.page.total > list.page.items.len() as u64 {
        b.note(format!(
            "Showing the {} most recent of {} incidents.",
            list.page.items.len(),
            list.page.total
        ));
    }
    b.note(
        "Incidents are: agent runs that failed, emergency stops, runs recovered after an \
         interruption, tool executions whose outcome was never confirmed, tasks that moved to \
         failed, accounts that became unavailable, and failed workflows. Emergency stops and \
         account outages are listed whatever the company filter.",
    );
    b.finish(&list)
}

async fn reliability(ctx: &Ctx<'_>) -> AnalyticsResult<ReportSection> {
    let mut b = Builder::new(SectionKind::Reliability);
    b.ignored(ctx.filter, &RECOVERY_DIMENSIONS, "provider recovery times");
    b.ignored(ctx.filter, &HANDOVER_DIMENSIONS, "handover outcomes");
    let rec = ctx.svc.recovery(ctx.filter, ctx.range).await?;
    let hand = ctx.svc.handover_outcomes(ctx.filter, ctx.range).await?;

    let episodes = rec.episodes.value.unwrap_or(0);
    match (&rec.time_to_recovery_seconds.value, episodes) {
        (_, 0) => b.say("No provider failure episode began in the period."),
        (Some(d), n) => b.say(format!(
            "{n} provider failure episode(s) began in the period; {} recovered, with a mean time \
             to recovery of {} (median {}, longest {}).",
            d.count,
            format_duration(d.mean),
            format_duration(d.p50),
            format_duration(d.max)
        )),
        (None, n) => b.say(format!(
            "{n} provider failure episode(s) began in the period and none has a recorded recovery yet."
        )),
    }
    let counts = hand.counts.value.clone().unwrap_or_default();
    match (counts.total, hand.success_rate.value) {
        (0, _) => b.say("No handover report was written in the period."),
        (n, Some(rate)) => b.say(format!(
            "{n} handover(s) were written; of the {} whose run has ended, {} continued to completion ({}).",
            counts.continued_to_completion + counts.run_failed,
            counts.continued_to_completion,
            format_percent(rate)
        )),
        (n, None) => b.say(format!(
            "{n} handover(s) were written; none of the runs involved has ended yet."
        )),
    }

    let mut t = Table::new(
        "failure_episodes",
        "Provider failure episodes, newest first",
        &[
            "account_id",
            "started",
            "recovered",
            "time_to_recovery",
            "worst_status",
            "error_kind",
        ],
    );
    for ep in rec.list.iter().take(TABLE_LIMIT as usize) {
        t.push(vec![
            Cell::text(ep.account_id.clone()),
            Cell::Time(ep.started_at),
            Cell::time(ep.recovered_at),
            Cell::duration(
                ep.recovered_at
                    .map(|r| crate::range::seconds_between(ep.started_at, r)),
            ),
            Cell::text(ep.worst_status.clone()),
            Cell::opt_text(ep.error_kind.clone()),
        ]);
    }
    b.tables.push(t);

    let mut t = Table::new(
        "handovers",
        "Handover outcomes by reason",
        &[
            "reason",
            "handovers",
            "continued_to_completion",
            "run_failed",
            "handed_over_again",
            "still_open",
        ],
    );
    for (reason, c) in &hand.by_reason {
        t.push(vec![
            Cell::text(reason.clone()),
            Cell::count(c.total),
            Cell::count(c.continued_to_completion),
            Cell::count(c.run_failed),
            Cell::count(c.handed_over_again),
            Cell::count(c.still_open),
        ]);
    }
    b.tables.push(t);

    b.basis("Time to recovery", &rec.time_to_recovery_seconds);
    b.basis("Handover success rate", &hand.success_rate);
    b.note(
        "A failure episode runs from an account's first recorded change to degraded or \
         unavailable until its next recorded change to healthy.",
    );
    b.note(
        "Handover success = handovers whose run later completed / handovers whose run ended; a \
         handover followed by another handover, or whose run is still open, is not decided.",
    );

    #[derive(Serialize)]
    struct Data<'a> {
        recovery: &'a crate::activity::RecoveryStats,
        handovers: &'a crate::activity::HandoverOutcomes,
    }
    b.finish(&Data {
        recovery: &rec,
        handovers: &hand,
    })
}
