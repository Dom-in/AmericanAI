//! AI resources: what the connected accounts and models actually did.

pub mod health;
pub mod spend;
pub mod usage;

use crate::error::AnalyticsResult;
use crate::events::{self, EVENT_LOG_NOTE, Window};
use crate::filter::{Dimension, Filter};
use crate::measured::{Coverage, Measured};
use crate::range::{TimeRange, UtcOffset};
use crate::scope::{employees_in_scope, in_scope};
use crate::sql::{Sql, get_opt_f64, get_string, get_ts, get_u64};
use crate::stats::Distribution;
use chrono::{DateTime, Utc};
use health::{Availability, CurrentHealth, ProviderLimits};
use serde::{Deserialize, Serialize};
use spend::{Budget, BudgetScope};
use sqlx::{Row, SqlitePool};
use std::collections::BTreeMap;
use usage::{ErrorBreakdown, UsageFigures};

pub(crate) const KIND_FALLBACK: &str = "model_fallback";
pub(crate) const KIND_SWITCH: &str = "agent_model_switched";

/// Everything the AI Resources screen shows for one account.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountResources {
    pub account_id: String,
    pub provider: String,
    pub display_name: String,
    pub enabled: bool,
    pub health: CurrentHealth,
    pub usage: UsageFigures,
    pub errors: ErrorBreakdown,
    pub latency_ms: Measured<Distribution>,
    pub availability: Availability,
    pub budget: Budget,
    pub limits: ProviderLimits,
}

/// Dimensions [`accounts`] honours for *which accounts are listed*; the usage
/// figures inside each account honour every dimension.
pub const ACCOUNT_DIMENSIONS: [Dimension; 2] = [Dimension::Account, Dimension::Provider];

pub(crate) async fn accounts(
    pool: &SqlitePool,
    filter: &Filter,
    range: &TimeRange,
    now: DateTime<Utc>,
) -> AnalyticsResult<Vec<AccountResources>> {
    let mut sql = Sql::new(
        "SELECT id, provider, display_name, enabled, monthly_limit_usd, health
         FROM provider_accounts WHERE 1 = 1",
    );
    if let Some(a) = filter.account {
        sql.push_bind("AND id = ?", a.to_string());
    }
    if let Some(p) = &filter.provider {
        sql.push_bind("AND provider = ?", p.clone());
    }
    sql.push("ORDER BY priority, created_at, id");
    let rows = sql.fetch_all(pool).await?;
    let history = health::health_history(pool, range.end).await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in &rows {
        let id = get_string(r, "id")?;
        let enabled: bool = r.try_get("enabled")?;
        let limit = get_opt_f64(r, "monthly_limit_usd")?;
        let health_json = get_string(r, "health")?;
        let account: aai_core::id::AccountId = id.parse().map_err(|_| {
            crate::error::AnalyticsError::corrupt("provider_accounts", format!("id {id:?}"))
        })?;
        let scoped = Filter {
            account: Some(account),
            provider: None,
            ..filter.clone()
        };
        let month_scope = Filter {
            account: Some(account),
            ..Filter::default()
        };
        out.push(AccountResources {
            provider: get_string(r, "provider")?,
            display_name: get_string(r, "display_name")?,
            enabled,
            health: health::parse_current_health(&health_json, enabled, now)?,
            usage: usage::totals(pool, &scoped, range).await?.figures(),
            errors: usage::errors(pool, &scoped, range).await?,
            latency_ms: usage::latency(pool, &scoped, range).await?,
            availability: health::availability_from_history(
                &id,
                history.get(&id).map_or(&[][..], Vec::as_slice),
                range,
                now,
            ),
            budget: spend::budget(
                pool,
                BudgetScope::Account { id: id.clone() },
                &month_scope,
                limit,
                now,
                range.offset,
            )
            .await?,
            limits: health::provider_limits(pool, &id, range, now).await?,
            account_id: id,
        });
    }
    Ok(out)
}

/// Month-to-date spend of a company against `companies.monthly_budget_usd`.
///
/// A request belongs to a company through its employee or, failing that, its
/// task. Requests with neither (connection tests, owner chat outside a
/// company) cannot be attributed and are not part of any company's spend.
pub(crate) async fn company_budget(
    pool: &SqlitePool,
    company: aai_core::id::CompanyId,
    now: DateTime<Utc>,
    offset: UtcOffset,
) -> AnalyticsResult<Budget> {
    let row = sqlx::query("SELECT monthly_budget_usd FROM companies WHERE id = ?")
        .bind(company.to_string())
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| crate::error::AnalyticsError::NotFound {
            entity: "company",
            id: company.to_string(),
        })?;
    let limit = get_opt_f64(&row, "monthly_budget_usd")?;
    spend::budget(
        pool,
        BudgetScope::Company {
            id: company.to_string(),
        },
        &Filter::company(company),
        limit,
        now,
        offset,
    )
    .await
}

/// A fallback (router moved a request) or a model switch (an agent run moved
/// to another model), as recorded in the event log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwitchEvent {
    pub at: DateTime<Utc>,
    pub kind: SwitchKind,
    pub from_account: Option<String>,
    pub from_model: Option<String>,
    pub to_account: Option<String>,
    pub to_model: Option<String>,
    /// The recorded reason (router reason text, or the handover reason type).
    pub reason: Option<String>,
    pub employee_id: Option<String>,
    pub task_id: Option<String>,
    pub summary: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwitchKind {
    Fallback,
    ModelSwitch,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReasonCount {
    pub kind: SwitchKind,
    pub reason: Option<String>,
    pub count: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SwitchSummary {
    pub fallbacks: Measured<u64>,
    pub model_switches: Measured<u64>,
    pub by_reason: Vec<ReasonCount>,
    /// The most recent events, newest first (at most [`SWITCH_LIST_LIMIT`]).
    pub recent: Vec<SwitchEvent>,
    /// Events that carry no employee and therefore could not be matched to a
    /// company / department / employee filter. Zero when no such filter is set.
    pub excluded_unattributed: u64,
}

pub const SWITCH_LIST_LIMIT: usize = 100;
pub const SWITCH_DIMENSIONS: [Dimension; 5] = [
    Dimension::Company,
    Dimension::Department,
    Dimension::Employee,
    Dimension::Account,
    Dimension::Model,
];

pub(crate) async fn switches(
    pool: &SqlitePool,
    filter: &Filter,
    range: &TimeRange,
) -> AnalyticsResult<SwitchSummary> {
    let scope = employees_in_scope(pool, filter).await?;
    let rows = events::fetch(pool, &[KIND_FALLBACK, KIND_SWITCH], Window::In(*range)).await?;
    let account = filter.account.map(|a| a.to_string());
    let mut kept = Vec::new();
    let mut excluded = 0u64;
    for e in &rows {
        let kind = if e.kind == KIND_FALLBACK {
            SwitchKind::Fallback
        } else {
            SwitchKind::ModelSwitch
        };
        // The router writes `model`, the runtime's ModelRef writes `model_id`.
        let model_of = |side: &str| -> Option<String> {
            let v = e.payload.get(side)?;
            v.get("model")
                .or_else(|| v.get("model_id"))
                .and_then(|m| m.as_str())
                .map(str::to_string)
        };
        let reason = match kind {
            SwitchKind::Fallback => e.text("/reason").map(str::to_string),
            SwitchKind::ModelSwitch => e
                .text("/reason/type")
                .or_else(|| e.text("/reason"))
                .map(str::to_string),
        };
        let ev = SwitchEvent {
            at: e.at,
            kind,
            from_account: e.text("/from/account_id").map(str::to_string),
            from_model: model_of("from"),
            to_account: e.text("/to/account_id").map(str::to_string),
            to_model: model_of("to"),
            reason,
            employee_id: e.text("/employee_id").map(str::to_string),
            task_id: e.text("/task_id").map(str::to_string),
            summary: e.summary.clone(),
        };
        if let Some(a) = &account
            && ev.from_account.as_ref() != Some(a)
            && ev.to_account.as_ref() != Some(a)
        {
            continue;
        }
        if let Some(m) = &filter.model
            && ev.from_model.as_ref() != Some(m)
            && ev.to_model.as_ref() != Some(m)
        {
            continue;
        }
        if !in_scope(&scope, ev.employee_id.as_deref()) {
            if ev.employee_id.is_none() {
                excluded += 1;
            }
            continue;
        }
        kept.push(ev);
    }
    let mut reasons: BTreeMap<(SwitchKind, Option<String>), u64> = BTreeMap::new();
    for ev in &kept {
        *reasons.entry((ev.kind, ev.reason.clone())).or_default() += 1;
    }
    let count = |k: SwitchKind| {
        let n = kept.iter().filter(|e| e.kind == k).count() as u64;
        Measured::computed_with(
            n,
            Coverage::complete(n, "recorded events").with_note(EVENT_LOG_NOTE),
        )
    };
    let fallbacks = count(SwitchKind::Fallback);
    let model_switches = count(SwitchKind::ModelSwitch);
    let mut by_reason: Vec<ReasonCount> = reasons
        .into_iter()
        .map(|((kind, reason), count)| ReasonCount {
            kind,
            reason,
            count,
        })
        .collect();
    by_reason.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.kind.cmp(&b.kind)));
    kept.reverse();
    kept.truncate(SWITCH_LIST_LIMIT);
    Ok(SwitchSummary {
        fallbacks,
        model_switches,
        by_reason,
        recent: kept,
        excluded_unattributed: excluded,
    })
}

/// Measured routing statistics for one (account, model, task kind), from
/// `router_model_stats`. These are running totals since the row was created:
/// they are **not** restricted to any time range.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelQuality {
    pub account_id: String,
    pub model_id: String,
    pub task_kind: String,
    pub requests: Measured<u64>,
    /// `successes / requests`.
    pub success_rate: Measured<f64>,
    /// Mean latency of successful requests, in milliseconds.
    pub mean_latency_ms: Measured<f64>,
    /// `verified_passes / (verified_passes + verified_failures)`: share of
    /// produced work that passed task verification. Unknown until the task
    /// engine has reported at least one verification.
    pub verification_pass_rate: Measured<f64>,
    /// Sum of the costs the router could compute. Always flagged as a lower
    /// bound: the table does not record how many requests had no known cost.
    pub known_cost_usd: Measured<f64>,
    pub updated_at: DateTime<Utc>,
}

pub const QUALITY_DIMENSIONS: [Dimension; 3] =
    [Dimension::Account, Dimension::Model, Dimension::TaskKind];

pub(crate) async fn model_quality(
    pool: &SqlitePool,
    filter: &Filter,
) -> AnalyticsResult<Vec<ModelQuality>> {
    let mut sql = Sql::new(
        "SELECT account_id, model_id, task_kind, requests, successes, total_latency_ms,
                known_cost_usd, verified_passes, verified_failures, updated_at
         FROM router_model_stats WHERE 1 = 1",
    );
    if let Some(a) = filter.account {
        sql.push_bind("AND account_id = ?", a.to_string());
    }
    if let Some(m) = &filter.model {
        sql.push_bind("AND model_id = ?", m.clone());
    }
    if let Some(k) = &filter.task_kind {
        sql.push_bind("AND task_kind = ?", k.clone());
    }
    sql.push("ORDER BY requests DESC, account_id, model_id, task_kind");
    let rows = sql.fetch_all(pool).await?;
    rows.iter()
        .map(|r| {
            let requests = get_u64(r, "requests")?;
            let successes = get_u64(r, "successes")?;
            let latency = get_u64(r, "total_latency_ms")?;
            let passes = get_u64(r, "verified_passes")?;
            let failures = get_u64(r, "verified_failures")?;
            let cost = get_opt_f64(r, "known_cost_usd")?.unwrap_or(0.0);
            let mean_latency_ms = if successes == 0 {
                Measured::unknown_with(
                    "no successful requests recorded",
                    Coverage::none("successful requests"),
                )
            } else {
                Measured::computed(
                    latency as f64 / successes as f64,
                    successes,
                    "successful requests",
                )
            };
            let mut known_cost_usd = if successes == 0 {
                Measured::unknown_with(
                    "no successful requests recorded",
                    Coverage::none("successful requests"),
                )
            } else {
                Measured::computed_with(
                    cost,
                    Coverage::new(0, successes, "successful requests").with_note(
                        "the router sums only costs it could compute and does not record how \
                         many requests had none",
                    ),
                )
            };
            known_cost_usd.lower_bound = known_cost_usd.value.is_some();
            Ok(ModelQuality {
                account_id: get_string(r, "account_id")?,
                model_id: get_string(r, "model_id")?,
                task_kind: get_string(r, "task_kind")?,
                requests: Measured::count(requests, "requests"),
                success_rate: Measured::ratio(successes, requests, "requests"),
                mean_latency_ms,
                verification_pass_rate: Measured::ratio(
                    passes,
                    passes + failures,
                    "verified results",
                ),
                known_cost_usd,
                updated_at: get_ts(r, "updated_at", "router_model_stats")?,
            })
        })
        .collect()
}
