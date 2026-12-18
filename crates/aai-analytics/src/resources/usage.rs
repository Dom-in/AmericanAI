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
                "e.name",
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

/// `(account_id, model_id)` pairs whose pricing provenance is "local" and
/// that have no user pricing override.
pub(crate) async fn local_models(pool: &SqlitePool) -> AnalyticsResult<HashSet<(String, String)>> {
    let rows = sqlx::query(
        "SELECT account_id, model_id FROM models
         WHERE json_valid(info) AND json_extract(info, '$.pricing.source') = 'local'
           AND (NOT json_valid(overrides) OR json_extract(overrides, '$.pricing') IS NULL)",
    )
    .fetch_all(pool)
    .await?;
    rows.iter()
        .map(|r| Ok((r.try_get("account_id")?, r.try_get("model_id")?)))
        .collect()
}

struct GroupedRow {
    key: Option<String>,
    label: Option<String>,
    model: String,
    first_at: Option<DateTime<Utc>>,
    agg: Agg,
}

/// Run an aggregate grouped by `key_expr` and by (account, model); the latter
/// lets requests to local models be told apart without a per-row join.
async fn grouped(
    pool: &SqlitePool,
    select_key: Sql,
    label_expr: &'static str,
    scope: &Sql,
) -> AnalyticsResult<Vec<GroupedRow>> {
    let local = local_models(pool).await?;
    let mut sql = Sql::new("SELECT");
    sql.append(&select_key);
    sql.push("AS k, MAX(");
    sql.push(label_expr);
    sql.push(") AS label, u.account_id AS account_id, u.model_id AS model_id,");
    sql.push(AGG);
    sql.append(scope);
    sql.push("GROUP BY k, u.account_id, u.model_id");
    let rows = sql.fetch_all(pool).await?;
    rows.iter()
        .map(|r| {
            let account = get_string(r, "account_id")?;
            let model = get_string(r, "model_id")?;
            let mut agg = Agg::from_row(r)?;
            if local.contains(&(account, model.clone())) {
                agg.local_requests = agg.requests;
            }
            Ok(GroupedRow {
                key: get_opt_string(r, "k")?,
                label: get_opt_string(r, "label")?,
                model,
                first_at: get_opt_ts(r, "first_at", "model_usage")?,
                agg,
            })
        })
        .collect()
}

/// Totals over everything the filter and range select.
pub(crate) async fn totals(
    pool: &SqlitePool,
    filter: &Filter,
    range: &TimeRange,
) -> AnalyticsResult<Agg> {
    let scope = usage_scope(filter, range, Joins::default());
    let rows = grouped(pool, Sql::new("NULL"), "NULL", &scope).await?;
    let mut total = Agg::default();
    for r in &rows {
        total.add(&r.agg);
    }
    Ok(total)
}

/// (group key, model when grouping by account and model)
type GroupSlot = (Option<String>, Option<String>);

/// Usage per group, busiest first.
pub(crate) async fn breakdown(
    pool: &SqlitePool,
    filter: &Filter,
    range: &TimeRange,
    group: UsageGroup,
    page: Page,
) -> AnalyticsResult<Paged<UsageRow>> {
    let (key_expr, label_expr, joins) = group.spec();
    let scope = usage_scope(filter, range, joins);
    let rows = grouped(pool, Sql::new(key_expr), label_expr, &scope).await?;
    let mut folded: BTreeMap<GroupSlot, (Option<String>, Agg)> = BTreeMap::new();
    for r in rows {
        let model = (group == UsageGroup::AccountModel).then(|| r.model.clone());
        let slot = folded
            .entry((r.key, model))
            .or_insert((None, Agg::default()));
        slot.0 = slot.0.take().or(r.label);
        slot.1.add(&r.agg);
    }
    let mut items: Vec<(UsageRow, u64)> = folded
        .into_iter()
        .map(|((key, model), (label, agg))| {
            (
                UsageRow {
                    key,
                    label,
                    model,
                    figures: agg.figures(),
                },
                agg.requests,
            )
        })
        .collect();
    items.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.key.cmp(&b.0.key)));
    let total = items.len() as u64;
    let items = items
        .into_iter()
        .map(|(row, _)| row)
        .skip(page.offset as usize)
        .take(page.limit as usize)
        .collect();
    Ok(Paged { items, total, page })
}

/// Raw sums per time bucket, every bucket of the range present.
pub(crate) async fn series_agg(
    pool: &SqlitePool,
    filter: &Filter,
    range: &TimeRange,
    bucket: Bucket,
) -> AnalyticsResult<Vec<(BucketSpan, Agg)>> {
    let scope = usage_scope(filter, range, Joins::default());
    let mut key = Sql::new(bucket.sql_key(TsColumn::UsageAt));
    key.bind(range.offset.sqlite_modifier());
    let rows = grouped(pool, key, "NULL", &scope).await?;
    let first = rows.iter().filter_map(|r| r.first_at).min();
    let mut by_key: BTreeMap<String, Agg> = BTreeMap::new();
    for r in &rows {
        if let Some(k) = &r.key {
            by_key.entry(k.clone()).or_default().add(&r.agg);
        }
    }
    Ok(bucket
        .series(range, first)?
        .into_iter()
        .map(|b| {
            let agg = by_key.get(&b.key).copied().unwrap_or_default();
            (b, agg)
        })
        .collect())
}

/// Usage per time bucket, every bucket of the range present.
pub(crate) async fn series(
    pool: &SqlitePool,
    filter: &Filter,
    range: &TimeRange,
    bucket: Bucket,
) -> AnalyticsResult<Vec<UsagePoint>> {
    Ok(series_agg(pool, filter, range, bucket)
        .await?
        .into_iter()
        .map(|(bucket, agg)| UsagePoint {
            bucket,
            figures: agg.figures(),
        })
        .collect())
}

/// How the gateway's router treats a failure. Mirrors
/// `aai_gateway::ProviderError::{kind, class}`; a kind this crate does not
/// know is reported as `Unclassified`, never forced into a class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureClass {
    /// Network blips, 5xx, rate limits, timeouts.
    Transient,
    /// Quota exhausted, bad or missing credentials.
    AccountUnavailable,
    /// The model cannot serve this request (not found, context too long, unsupported).
    ModelIncompatible,
    /// The request itself was bad.
    Fatal,
    /// No error kind recorded, or one this crate does not know.
    Unclassified,
}

impl FailureClass {
    pub fn of(error_kind: Option<&str>) -> Self {
        match error_kind {
            Some("rate_limited" | "server" | "network" | "timeout") => Self::Transient,
            Some("quota_exhausted" | "auth" | "missing_credential") => Self::AccountUnavailable,
            Some("model_not_found" | "context_too_long" | "unsupported") => Self::ModelIncompatible,
            Some("invalid_request" | "decode") => Self::Fatal,
            _ => Self::Unclassified,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Transient => "transient",
            Self::AccountUnavailable => "account unavailable",
            Self::ModelIncompatible => "model incompatible",
            Self::Fatal => "fatal",
            Self::Unclassified => "unclassified",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ErrorKindRow {
    /// `model_usage.error_kind`; `None` when a failure was stored without one.
    pub kind: Option<String>,
    pub class: FailureClass,
    pub count: u64,
    /// `count / all requests in the selection`.
    pub rate: Measured<f64>,
    pub last_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ErrorClassRow {
    pub class: FailureClass,
    pub count: u64,
    pub rate: Measured<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ErrorBreakdown {
    pub requests: Measured<u64>,
    pub failed: Measured<u64>,
    pub error_rate: Measured<f64>,
    /// Only kinds that occurred, most frequent first.
    pub by_kind: Vec<ErrorKindRow>,
    /// Only classes that occurred.
    pub by_class: Vec<ErrorClassRow>,
}

pub(crate) async fn errors(
    pool: &SqlitePool,
    filter: &Filter,
    range: &TimeRange,
) -> AnalyticsResult<ErrorBreakdown> {
    let scope = usage_scope(filter, range, Joins::default());
    let mut sql = Sql::new(
        "SELECT u.success AS success, u.error_kind AS kind, COUNT(*) AS n, MAX(u.at) AS last_at",
    );
    sql.append(&scope);
    sql.push("GROUP BY u.success, u.error_kind");
    let rows = sql.fetch_all(pool).await?;
    let mut requests = 0u64;
    let mut failures: Vec<(Option<String>, u64, Option<DateTime<Utc>>)> = Vec::new();
    for r in &rows {
        let n = get_u64(r, "n")?;
        requests += n;
        let success: bool = r.try_get("success")?;
        if !success {
            failures.push((
                get_opt_string(r, "kind")?,
                n,
                get_opt_ts(r, "last_at", "model_usage")?,
            ));
        }
    }
    failures.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let failed: u64 = failures.iter().map(|f| f.1).sum();
    let mut classes: BTreeMap<FailureClass, u64> = BTreeMap::new();
    let by_kind = failures
        .into_iter()
        .map(|(kind, count, last_at)| {
            let class = FailureClass::of(kind.as_deref());
            *classes.entry(class).or_default() += count;
            ErrorKindRow {
                kind,
                class,
                count,
                rate: Measured::ratio(count, requests, "requests"),
                last_at,
            }
        })
        .collect();
    Ok(ErrorBreakdown {
        requests: Measured::count(requests, "requests"),
        failed: Measured::count(failed, "requests"),
        error_rate: Measured::ratio(failed, requests, "requests"),
        by_kind,
        by_class: classes
            .into_iter()
            .map(|(class, count)| ErrorClassRow {
                class,
                count,
                rate: Measured::ratio(count, requests, "requests"),
            })
            .collect(),
    })
}

/// Latency distribution in milliseconds over *successful* requests (a failed
/// request's duration is time-to-error, a different quantity).
pub(crate) async fn latency(
    pool: &SqlitePool,
    filter: &Filter,
    range: &TimeRange,
) -> AnalyticsResult<Measured<Distribution>> {
    let scope = usage_scope(filter, range, Joins::default());
    let mut sql = Sql::new("SELECT u.latency_ms AS ms");
    sql.append(&scope);
    sql.push("AND u.success = 1");
    let rows = sql.fetch_all(pool).await?;
    let mut samples = Vec::with_capacity(rows.len());
    for r in &rows {
        let ms: i64 = r.try_get("ms")?;
        samples.push(ms as f64);
    }
    Ok(match Distribution::from_samples(samples) {
        Some(d) => {
            let n = d.count;
            Measured::computed(d, n, "successful requests")
        }
        None => Measured::unknown_with(
            "no successful requests recorded in this selection",
            Coverage::none("successful requests"),
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failure_classes_mirror_the_gateway() {
        assert_eq!(
            FailureClass::of(Some("rate_limited")),
            FailureClass::Transient
        );
        assert_eq!(
            FailureClass::of(Some("quota_exhausted")),
            FailureClass::AccountUnavailable
        );
        assert_eq!(
            FailureClass::of(Some("context_too_long")),
            FailureClass::ModelIncompatible
        );
        assert_eq!(FailureClass::of(Some("decode")), FailureClass::Fatal);
        assert_eq!(
            FailureClass::of(Some("something_new")),
            FailureClass::Unclassified
        );
        assert_eq!(FailureClass::of(None), FailureClass::Unclassified);
    }

    #[test]
    fn empty_aggregate_has_no_derived_figures() {
        let f = Agg::default().figures();
        assert_eq!(f.requests.value, Some(0));
        assert_eq!(f.cost_usd.value, None);
        assert_eq!(f.input_tokens.value, None);
        assert_eq!(f.error_rate.value, None);
    }

    #[test]
    fn all_failed_requests_leave_cost_unknown_with_a_true_reason() {
        let a = Agg {
            requests: 3,
            ..Agg::default()
        };
        let f = a.figures();
        assert_eq!(f.cost_usd.value, None);
        assert!(
            f.cost_usd
                .unknown_reason()
                .is_some_and(|r| r.contains("all 3 request(s)"))
        );
        assert_eq!(f.error_rate.value, Some(1.0));
    }

    #[test]
    fn scope_only_joins_what_the_filter_needs() {
        let r = TimeRange::new(
            DateTime::<Utc>::UNIX_EPOCH,
            DateTime::<Utc>::UNIX_EPOCH + chrono::Duration::days(1),
            crate::range::UtcOffset::UTC,
        )
        .unwrap();
        let plain = usage_scope(&Filter::default(), &r, Joins::default());
        assert!(!plain.text().contains("JOIN"));
        let f = Filter {
            provider: Some("anthropic".into()),
            ..Filter::default()
        };
        let s = usage_scope(&f, &r, Joins::default());
        assert!(s.text().contains("JOIN provider_accounts") && !s.text().contains("JOIN tasks"));
    }
}
