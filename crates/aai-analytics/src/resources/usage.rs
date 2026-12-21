//! Requests, tokens, cost, errors and latency from `model_usage`.
//!
//! One row of `model_usage` is one request the gateway actually made.
//! `input_tokens`, `output_tokens` and `cost_usd` are NULL when the provider
//! did not report them / pricing was unknown, and are never filled in here.

use crate::error::AnalyticsResult;
use crate::filter::{Dimension, Filter, Page, Paged};
use crate::measured::{Coverage, Measured};
use crate::range::{Bucket, BucketSpan, TimeRange, TsColumn};
use crate::sql::{Sql, get_opt_f64, get_opt_string, get_opt_ts, get_string, get_u64};
use crate::stats::Distribution;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};
use std::collections::{BTreeMap, HashSet};

mod errors;

pub use errors::*;

mod queries;

pub(crate) use queries::*;

/// Filter dimensions usage queries honour.
pub const USAGE_DIMENSIONS: [Dimension; 8] = Dimension::ALL;

/// The figures of a set of requests.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageFigures {
    pub requests: Measured<u64>,
    pub succeeded: Measured<u64>,
    pub failed: Measured<u64>,
    /// `failed / requests`; unknown without requests.
    pub error_rate: Measured<f64>,
    /// Sum of provider-reported input tokens over the requests that have them.
    pub input_tokens: Measured<u64>,
    pub output_tokens: Measured<u64>,
    /// Sum of recorded costs. A lower bound when any successful request has
    /// no recorded cost.
    pub cost_usd: Measured<f64>,
    /// Requests served by models whose pricing provenance is "local": they
    /// have no API cost. Hardware and electricity are not tracked, so this
    /// is not a statement that they were free.
    pub local_requests: Measured<u64>,
}

/// How usage can be grouped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageGroup {
    Account,
    Provider,
    Model,
    /// One row per model on each account.
    AccountModel,
    Employee,
    Department,
    Project,
    Purpose,
    TaskKind,
}

/// One group of a usage breakdown.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageRow {
    /// Stored id / value of the group; `None` collects the requests that carry
    /// no value for this dimension (e.g. requests made outside any task).
    pub key: Option<String>,
    /// Display name, when the referenced record still exists.
    pub label: Option<String>,
    /// Model id, for [`UsageGroup::AccountModel`] rows.
    pub model: Option<String>,
    pub figures: UsageFigures,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsagePoint {
    pub bucket: BucketSpan,
    pub figures: UsageFigures,
}

/// Raw sums of one group. Kept separate from [`UsageFigures`] so groups can
/// be folded together before provenance is attached.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Agg {
    pub requests: u64,
    pub successes: u64,
    pub in_sum: u64,
    pub in_known: u64,
    pub in_missing: u64,
    pub out_sum: u64,
    pub out_known: u64,
    pub out_missing: u64,
    pub cost_sum: f64,
    pub cost_known: u64,
    pub cost_missing: u64,
    pub local_requests: u64,
}

impl Agg {
    fn from_row(r: &SqliteRow) -> AnalyticsResult<Self> {
        Ok(Self {
            requests: get_u64(r, "requests")?,
            successes: get_u64(r, "successes")?,
            in_sum: get_u64(r, "in_sum")?,
            in_known: get_u64(r, "in_known")?,
            in_missing: get_u64(r, "in_missing")?,
            out_sum: get_u64(r, "out_sum")?,
            out_known: get_u64(r, "out_known")?,
            out_missing: get_u64(r, "out_missing")?,
            cost_sum: get_opt_f64(r, "cost_sum")?.unwrap_or(0.0),
            cost_known: get_u64(r, "cost_known")?,
            cost_missing: get_u64(r, "cost_missing")?,
            local_requests: 0,
        })
    }

    pub(crate) fn add(&mut self, o: &Agg) {
        self.requests += o.requests;
        self.successes += o.successes;
        self.in_sum += o.in_sum;
        self.in_known += o.in_known;
        self.in_missing += o.in_missing;
        self.out_sum += o.out_sum;
        self.out_known += o.out_known;
        self.out_missing += o.out_missing;
        self.cost_sum += o.cost_sum;
        self.cost_known += o.cost_known;
        self.cost_missing += o.cost_missing;
        self.local_requests += o.local_requests;
    }

    pub(crate) fn figures(&self) -> UsageFigures {
        let failed = self.requests - self.successes.min(self.requests);
        UsageFigures {
            requests: Measured::count(self.requests, "requests"),
            succeeded: Measured::count(self.successes, "requests"),
            failed: Measured::count(failed, "requests"),
            error_rate: Measured::ratio(failed, self.requests, "requests"),
            input_tokens: partial_sum(
                self.in_sum,
                self.in_known,
                self.in_missing,
                self.requests,
                "the input token count",
            ),
            output_tokens: partial_sum(
                self.out_sum,
                self.out_known,
                self.out_missing,
                self.requests,
                "the output token count",
            ),
            cost_usd: partial_sum(
                self.cost_sum,
                self.cost_known,
                self.cost_missing,
                self.requests,
                "the cost",
            ),
            local_requests: Measured::count(self.local_requests, "requests"),
        }
    }
}

/// A sum over requests where the value may be missing.
///
/// `known` requests carry the value, `missing` *successful* requests do not.
/// Failed requests without the value are not counted as missing - the gateway
/// records no usage for a request that produced no response - but their
/// number is stated in the coverage note.
fn partial_sum<T>(sum: T, known: u64, missing: u64, requests: u64, what: &str) -> Measured<T> {
    let failed_blank = requests.saturating_sub(known + missing);
    let mut coverage = Coverage::new(known, known + missing, "requests");
    if failed_blank > 0 {
        coverage = coverage.with_note(format!(
            "{failed_blank} failed request(s) carry no value and are not counted as missing"
        ));
    }
    if coverage.total == 0 && requests > 0 {
        return Measured::unknown_with(
            format!("{what} was not recorded: all {requests} request(s) in this selection failed"),
            coverage,
        );
    }
    Measured::sum(sum, coverage, what)
}

const AGG: &str = "COUNT(*) AS requests,
    SUM(u.success = 1) AS successes,
    SUM(u.input_tokens) AS in_sum,
    SUM(u.input_tokens IS NOT NULL) AS in_known,
    SUM(u.success = 1 AND u.input_tokens IS NULL) AS in_missing,
    SUM(u.output_tokens) AS out_sum,
    SUM(u.output_tokens IS NOT NULL) AS out_known,
    SUM(u.success = 1 AND u.output_tokens IS NULL) AS out_missing,
    TOTAL(u.cost_usd) AS cost_sum,
    SUM(u.cost_usd IS NOT NULL) AS cost_known,
    SUM(u.success = 1 AND u.cost_usd IS NULL) AS cost_missing,
    MIN(u.at) AS first_at";

/// Which optional tables a statement needs.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Joins {
    pub employees: bool,
    pub tasks: bool,
    pub accounts: bool,
    pub projects: bool,
    pub departments: bool,
}

const TASK_KIND_EXPR: &str = "CASE WHEN json_valid(t.spec) THEN json_extract(t.spec, '$.kind') END";

/// `FROM model_usage u ... WHERE ...` for a filter and range. Joins are added
/// only when the filter (or the caller) needs them.
pub(crate) fn usage_scope(filter: &Filter, range: &TimeRange, mut joins: Joins) -> Sql {
    joins.employees |= filter.company.is_some() || filter.department.is_some() || joins.departments;
    joins.tasks |= filter.company.is_some()
        || filter.department.is_some()
        || filter.project.is_some()
        || filter.task_kind.is_some()
        || joins.projects
        || joins.departments;
    joins.accounts |= filter.provider.is_some();

    let mut sql = Sql::new("FROM model_usage u");
    if joins.employees {
        sql.push("LEFT JOIN employees e ON e.id = u.employee_id");
    }
    if joins.tasks {
        sql.push("LEFT JOIN tasks t ON t.id = u.task_id");
    }
    if joins.accounts {
        sql.push("LEFT JOIN provider_accounts a ON a.id = u.account_id");
    }
    if joins.projects {
        sql.push("LEFT JOIN projects p ON p.id = t.project_id");
    }
    if joins.departments {
        sql.push("LEFT JOIN departments d ON d.id = COALESCE(e.department_id, t.department_id)");
    }
    sql.push_bind("WHERE u.at >= ?", range.start_text());
    sql.push_bind("AND u.at < ?", range.end_text());
    if let Some(c) = filter.company {
        sql.push_bind(
            "AND COALESCE(e.company_id, t.company_id) = ?",
            c.to_string(),
        );
    }
    if let Some(d) = filter.department {
        sql.push_bind(
            "AND COALESCE(e.department_id, t.department_id) = ?",
            d.to_string(),
        );
    }
    if let Some(p) = filter.project {
        sql.push_bind("AND t.project_id = ?", p.to_string());
    }
    if let Some(e) = filter.employee {
        sql.push_bind("AND u.employee_id = ?", e.to_string());
    }
    if let Some(p) = &filter.provider {
        sql.push_bind("AND a.provider = ?", p.clone());
    }
    if let Some(a) = filter.account {
        sql.push_bind("AND u.account_id = ?", a.to_string());
    }
    if let Some(m) = &filter.model {
        sql.push_bind("AND u.model_id = ?", m.clone());
    }
    if let Some(k) = &filter.task_kind {
        sql.push("AND");
        sql.push(TASK_KIND_EXPR);
        sql.push_bind("= ?", k.clone());
    }
    sql
}

impl UsageGroup {
    /// (key expression, label expression, joins needed)
    fn spec(self) -> (&'static str, &'static str, Joins) {
        let j = Joins::default();
        match self {
            UsageGroup::Account | UsageGroup::AccountModel => (
                "u.account_id",
                "a.display_name",
                Joins {
                    accounts: true,
                    ..j
                },
            ),
            UsageGroup::Provider => (
                "a.provider",
                "a.provider",
                Joins {
                    accounts: true,
                    ..j
                },
            ),
            UsageGroup::Model => ("u.model_id", "u.model_id", j),
            UsageGroup::Employee => (
                "u.employee_id",
                // Someone of a deleted company: the name kept, with the company's.
                "COALESCE(e.name, (SELECT r.name || ' (' || d.name || ')' FROM deleted_company_refs r
                    JOIN deleted_companies d ON d.id = r.company_id WHERE r.id = u.employee_id))",
                Joins {
                    employees: true,
                    ..j
                },
            ),
            UsageGroup::Department => (
                "COALESCE(e.department_id, t.department_id)",
                "d.name",
                Joins {
                    departments: true,
                    ..j
                },
            ),
            UsageGroup::Project => (
                "t.project_id",
                "p.name",
                Joins {
                    projects: true,
                    ..j
                },
            ),
            UsageGroup::Purpose => ("u.purpose", "u.purpose", j),
            UsageGroup::TaskKind => (TASK_KIND_EXPR, TASK_KIND_EXPR, Joins { tasks: true, ..j }),
        }
    }
}

#[cfg(test)]
mod tests;
