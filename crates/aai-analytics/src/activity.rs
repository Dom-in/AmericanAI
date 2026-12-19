//! Activity and reliability: what happened, what went wrong, and how long
//! recovery took - all from recorded events and rows.

use crate::error::AnalyticsResult;
use crate::events::{self, EVENT_LOG_NOTE, Window};
use crate::filter::{Dimension, Filter, Page, Paged};
use crate::measured::{Coverage, Measured};
use crate::range::{Bucket, BucketSpan, TimeRange, TsColumn, seconds_between};
use crate::resources::health::{HealthChange, KIND_HEALTH, health_history};
use crate::sql::{Sql, get_opt_string, get_opt_ts, get_string, get_ts, get_u64};
use crate::stats::Distribution;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::collections::BTreeMap;

mod handovers;
mod incidents;

pub use handovers::*;
pub use incidents::*;

/// Dimensions the event-based queries honour. Events are matched through the
/// `company_id` / `employee_id` in their payload; events that carry neither
/// (account and model-request events, emergency stops) are left out when such
/// a filter is set.
pub const ACTIVITY_DIMENSIONS: [Dimension; 2] = [Dimension::Company, Dimension::Employee];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActivityPoint {
    pub bucket: BucketSpan,
    /// Only kinds that occurred in the bucket.
    pub by_kind: BTreeMap<String, u64>,
    pub total: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActivitySeries {
    /// Every bucket of the range, empty ones included.
    pub points: Vec<ActivityPoint>,
    pub totals_by_kind: BTreeMap<String, u64>,
    pub total: Measured<u64>,
}

const PAYLOAD_COMPANY: &str =
    "AND CASE WHEN json_valid(ev.payload) THEN json_extract(ev.payload, '$.company_id') END = ?";
const PAYLOAD_EMPLOYEE: &str =
    "AND CASE WHEN json_valid(ev.payload) THEN json_extract(ev.payload, '$.employee_id') END = ?";

pub(crate) async fn activity_series(
    pool: &SqlitePool,
    filter: &Filter,
    range: &TimeRange,
    bucket: Bucket,
) -> AnalyticsResult<ActivitySeries> {
    let mut sql = Sql::new("SELECT");
    sql.push(bucket.sql_key(TsColumn::EventAt))
        .bind(range.offset.sqlite_modifier());
    sql.push("AS k, ev.kind AS kind, COUNT(*) AS n, MIN(ev.at) AS first_at FROM events ev");
    sql.push_bind("WHERE ev.at >= ?", range.start_text());
    sql.push_bind("AND ev.at < ?", range.end_text());
    if let Some(c) = filter.company {
        sql.push_bind(PAYLOAD_COMPANY, c.to_string());
    }
    if let Some(e) = filter.employee {
        sql.push_bind(PAYLOAD_EMPLOYEE, e.to_string());
    }
    sql.push("GROUP BY k, ev.kind");
    let rows = sql.fetch_all(pool).await?;
    let mut by_bucket: BTreeMap<String, BTreeMap<String, u64>> = BTreeMap::new();
    let mut totals: BTreeMap<String, u64> = BTreeMap::new();
    let mut first: Option<DateTime<Utc>> = None;
    for r in &rows {
        let Some(key) = get_opt_string(r, "k")? else {
            continue;
        };
        let kind = get_string(r, "kind")?;
        let n = get_u64(r, "n")?;
        if let Some(at) = get_opt_ts(r, "first_at", "events")? {
            first = Some(first.map_or(at, |f| f.min(at)));
        }
        *by_bucket
            .entry(key)
            .or_default()
            .entry(kind.clone())
            .or_default() += n;
        *totals.entry(kind).or_default() += n;
    }
    let points = bucket
        .series(range, first)?
        .into_iter()
        .map(|b| {
            let by_kind = by_bucket.remove(&b.key).unwrap_or_default();
            ActivityPoint {
                total: by_kind.values().sum(),
                by_kind,
                bucket: b,
            }
        })
        .collect();
    let total: u64 = totals.values().sum();
    Ok(ActivitySeries {
        points,
        totals_by_kind: totals,
        total: Measured::computed_with(
            total,
            Coverage::complete(total, "recorded events").with_note(EVENT_LOG_NOTE),
        ),
    })
}

/// A period during which an account was not healthy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailureEpisode {
    pub account_id: String,
    /// First change to `degraded` or `unavailable` after a healthy state.
    pub started_at: DateTime<Utc>,
    /// The next change to `healthy`; `None` while the episode is still open.
    pub recovered_at: Option<DateTime<Utc>>,
    /// `unavailable` if the account was ever unavailable in the episode.
    pub worst_status: String,
    /// Error kind recorded when the episode began.
    pub error_kind: Option<String>,
}

/// Split one account's health history (oldest first) into failure episodes.
pub fn failure_episodes(account_id: &str, history: &[HealthChange]) -> Vec<FailureEpisode> {
    let failing = |s: &str| matches!(s, "degraded" | "unavailable");
    let mut out: Vec<FailureEpisode> = Vec::new();
    let mut open: Option<FailureEpisode> = None;
    for c in history {
        match (&mut open, failing(&c.status)) {
            (None, true) => {
                open = Some(FailureEpisode {
                    account_id: account_id.to_string(),
                    started_at: c.at,
                    recovered_at: None,
                    worst_status: c.status.clone(),
                    error_kind: c.error_kind.clone(),
                });
            }
            (Some(ep), true) => {
                if c.status == "unavailable" {
                    ep.worst_status = c.status.clone();
                }
            }
            (Some(_), false) if c.status == "healthy" => {
                if let Some(mut ep) = open.take() {
                    ep.recovered_at = Some(c.at);
                    out.push(ep);
                }
            }
            _ => {}
        }
    }
    out.extend(open);
    out
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecoveryStats {
    /// Failure episodes that began in the range.
    pub episodes: Measured<u64>,
    /// Of those, the ones still without a recorded recovery.
    pub unrecovered: Measured<u64>,
    /// Seconds from the start of an episode to the next `healthy` change, over
    /// the recovered episodes. `mean` is the mean time to recovery.
    pub time_to_recovery_seconds: Measured<Distribution>,
    /// The episodes themselves, newest first.
    pub list: Vec<FailureEpisode>,
}

pub const RECOVERY_DIMENSIONS: [Dimension; 1] = [Dimension::Account];

pub(crate) async fn recovery(
    pool: &SqlitePool,
    filter: &Filter,
    range: &TimeRange,
    now: DateTime<Utc>,
) -> AnalyticsResult<RecoveryStats> {
    let account = filter.account.map(|a| a.to_string());
    // Recoveries after the range end still close episodes that began in it.
    let history = health_history(pool, now.max(range.end)).await?;
    let mut list: Vec<FailureEpisode> = history
        .iter()
        .filter(|(id, _)| account.as_ref().is_none_or(|a| a == *id))
        .flat_map(|(id, changes)| failure_episodes(id, changes))
        .filter(|ep| range.contains(ep.started_at))
        .collect();
    list.sort_by_key(|ep| std::cmp::Reverse(ep.started_at));
    let total = list.len() as u64;
    let durations: Vec<f64> = list
        .iter()
        .filter_map(|ep| ep.recovered_at.map(|r| seconds_between(ep.started_at, r)))
        .collect();
    let recovered = durations.len() as u64;
    let coverage = Coverage::new(recovered, total, "failure episodes").with_note(EVENT_LOG_NOTE);
    let time_to_recovery_seconds = match Distribution::from_samples(durations) {
        Some(d) => Measured::computed_with(d, coverage),
        None if total == 0 => {
            Measured::unknown_with("no provider failure episode began in this range", coverage)
        }
        None => Measured::unknown_with(
            "none of the failure episodes in this range has a recorded recovery yet",
            coverage,
        ),
    };
    let events_cov = || Coverage::complete(total, "failure episodes").with_note(EVENT_LOG_NOTE);
    Ok(RecoveryStats {
        episodes: Measured::computed_with(total, events_cov()),
        unrecovered: Measured::computed_with(total - recovered, events_cov()),
        time_to_recovery_seconds,
        list,
    })
}

#[cfg(test)]
mod tests;
