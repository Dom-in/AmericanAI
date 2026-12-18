//! The dashboard tiles of the Overview screen, in one call.

use crate::activity::{self, IncidentKind};
use crate::error::{AnalyticsError, AnalyticsResult};
use crate::filter::{Filter, Page};
use crate::measured::{Coverage, Measured};
use crate::projects::{Completion, ProgressTask, TaskCounts, completion, count_tasks};
use crate::range::TimeRange;
use crate::resources::spend::Budget;
use crate::resources::usage::{self, UsageFigures};
use crate::resources::{self, health};
use crate::sql::{Sql, get_opt_f64, get_opt_string, get_opt_ts, get_string, get_u64};
use aai_core::id::CompanyId;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use std::collections::BTreeMap;

/// Agent runs that have not finished, by what they are doing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenRuns {
    pub total: u64,
    /// planning, researching, working, coding, testing, reviewing,
    /// switching_model, recovering
    pub active: u64,
    /// blocked, waiting_for_resources (failed runs are finished and listed
    /// under incidents)
    pub needing_attention: u64,
    pub paused: u64,
    pub by_status: BTreeMap<String, u64>,
}

/// Provider accounts as the gateway currently sees them. Accounts are global,
/// not per company.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountCounts {
    pub total: u64,
    pub enabled: u64,
    /// Enabled and not inside a cooldown at the time of the query.
    pub usable_now: u64,
    pub by_health: BTreeMap<String, u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Overview {
    pub company_id: String,
    pub company_name: String,
    pub range: TimeRange,
    pub generated_at: DateTime<Utc>,
    /// Employees by stored status.
    pub employees: Measured<BTreeMap<String, u64>>,
    /// All tasks of the company, as of now.
    pub tasks: Measured<TaskCounts>,
    /// Company-wide completion, same rules as a project's; unknown without tasks.
    pub completion: Measured<Completion>,
    pub tasks_completed_in_range: Measured<u64>,
    /// Transitions to `failed` recorded in the range.
    pub task_failures_in_range: Measured<u64>,
    pub projects_by_status: Measured<BTreeMap<String, u64>>,
    /// Model usage attributable to the company in the range.
    pub usage: UsageFigures,
    /// This calendar month's spend against the company's monthly budget.
    pub budget: Budget,
    pub open_runs: Measured<OpenRuns>,
    pub accounts: Measured<AccountCounts>,
    /// Tool calls waiting for the owner's decision right now.
    pub pending_approvals: Measured<u64>,
    /// Incidents in the range by kind (only kinds that occurred).
    pub incidents: Measured<BTreeMap<IncidentKind, u64>>,
}

async fn grouped_counts(
    pool: &SqlitePool,
    sql: &Sql,
) -> AnalyticsResult<(BTreeMap<String, u64>, u64)> {
    let mut map = BTreeMap::new();
    let mut total = 0;
    for r in &sql.fetch_all(pool).await? {
        let n = get_u64(r, "n")?;
        total += n;
        map.insert(get_string(r, "k")?, n);
    }
    Ok((map, total))
}

pub(crate) async fn overview(
    pool: &SqlitePool,
    company: CompanyId,
    range: &TimeRange,
    now: DateTime<Utc>,
) -> AnalyticsResult<Overview> {
    let id = company.to_string();
    let row = sqlx::query("SELECT name FROM companies WHERE id = ?")
        .bind(&id)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| AnalyticsError::NotFound {
            entity: "company",
            id: id.clone(),
        })?;
    let company_name: String = row.try_get("name")?;
    let filter = Filter::company(company);

    let mut sql = Sql::new("SELECT status AS k, COUNT(*) AS n FROM employees WHERE company_id = ?");
    sql.bind(id.clone()).push("GROUP BY status");
    let (employees, employee_total) = grouped_counts(pool, &sql).await?;

    let mut sql = Sql::new("SELECT status AS k, COUNT(*) AS n FROM projects WHERE company_id = ?");
    sql.bind(id.clone()).push("GROUP BY status");
    let (projects, project_total) = grouped_counts(pool, &sql).await?;

    let mut sql = Sql::new(
        "SELECT id, parent_id, status, deadline,
                CAST(CASE WHEN json_valid(spec) THEN json_extract(spec, '$.estimated_effort') END AS REAL) AS effort
         FROM tasks WHERE company_id = ?",
    );
    sql.bind(id.clone());
    let mut tasks = Vec::new();
    for r in &sql.fetch_all(pool).await? {
        tasks.push(ProgressTask {
            id: get_string(r, "id")?,
            parent: get_opt_string(r, "parent_id")?,
            status: get_string(r, "status")?,
            effort: get_opt_f64(r, "effort")?,
            deadline: get_opt_ts(r, "deadline", "tasks")?,
        });
    }
    let task_total = tasks.len() as u64;
    let completion = match completion(&tasks) {
        Some(c) => Measured::computed(c, task_total, "tasks"),
        None if tasks.is_empty() => {
            Measured::unknown_with("the company has no tasks", Coverage::none("tasks"))
        }
        None => Measured::unknown_with(
            "every task of the company is cancelled",
            Coverage::new(0, task_total, "tasks"),
        ),
    };

    let mut sql = Sql::new("SELECT COUNT(*) AS n FROM tasks WHERE company_id = ?");
    sql.bind(id.clone());
    sql.push_bind("AND completed_at >= ?", range.start_text());
    sql.push_bind("AND completed_at < ?", range.end_text());
    let completed_in_range = get_u64(&sql.fetch_one(pool).await?, "n")?;

    let mut sql = Sql::new(
        "SELECT COALESCE(SUM(to_status = 'failed'), 0) AS n, COUNT(*) AS rows_seen
         FROM task_status_history WHERE company_id = ?",
    );
    sql.bind(id.clone());
    sql.push_bind("AND at >= ?", range.start_text());
    sql.push_bind("AND at < ?", range.end_text());
    let r = sql.fetch_one(pool).await?;
    let failures = get_u64(&r, "n")?;
    let history_rows = get_u64(&r, "rows_seen")?;

    let mut sql = Sql::new(
        "SELECT status AS k, COUNT(*) AS n FROM agent_runs WHERE company_id = ? AND finished_at IS NULL",
    );
    sql.bind(id.clone()).push("GROUP BY status");
    let (by_status, run_total) = grouped_counts(pool, &sql).await?;
    let sum = |names: &[&str]| -> u64 { names.iter().filter_map(|n| by_status.get(*n)).sum() };
    let open_runs = OpenRuns {
        total: run_total,
        active: sum(&[
            "planning",
            "researching",
            "working",
            "coding",
            "testing",
            "reviewing",
            "switching_model",
            "recovering",
        ]),
        needing_attention: sum(&["blocked", "waiting_for_resources"]),
        paused: sum(&["paused"]),
        by_status,
    };

    let mut accounts = AccountCounts::default();
    for r in &sqlx::query("SELECT enabled, health FROM provider_accounts")
        .fetch_all(pool)
        .await?
    {
        let enabled: bool = r.try_get("enabled")?;
        let h = health::parse_current_health(&get_string(r, "health")?, enabled, now)?;
        accounts.total += 1;
        accounts.enabled += u64::from(enabled);
        accounts.usable_now += u64::from(h.usable_now);
        *accounts.by_health.entry(h.status).or_default() += 1;
    }
    let account_total = accounts.total;

    let mut sql = Sql::new(
        "SELECT COUNT(*) AS n FROM tool_approvals WHERE company_id = ? AND status = 'pending'",
    );
    sql.bind(id.clone());
    let pending = get_u64(&sql.fetch_one(pool).await?, "n")?;

    let incident_list = activity::incidents(pool, &filter, range, Page::first(1)).await?;
    let incident_total = incident_list.page.total;

    Ok(Overview {
        company_id: id,
        company_name,
        range: *range,
        generated_at: now,
        employees: Measured::computed(employees, employee_total, "employees"),
        tasks: Measured::computed(count_tasks(&tasks, now), task_total, "tasks"),
        completion,
        tasks_completed_in_range: Measured::count(completed_in_range, "tasks"),
        task_failures_in_range: Measured::computed(failures, history_rows, "status changes"),
        projects_by_status: Measured::computed(projects, project_total, "projects"),
        usage: usage::totals(pool, &filter, range).await?.figures(),
        budget: resources::company_budget(pool, company, now, range.offset).await?,
        open_runs: Measured::computed(open_runs, run_total, "open runs"),
        accounts: Measured::computed(accounts, account_total, "accounts"),
        pending_approvals: Measured::count(pending, "approval requests"),
        incidents: Measured::computed(incident_list.by_kind, incident_total, "incidents"),
    })
}
