//! Account health: current state, recorded changes, cooldowns, time spent
//! unavailable, and what is (not) known about provider limits.
//!
//! Sources: `provider_accounts.health` (JSON written by the gateway) for the
//! current state, and `account_health_changed` events for history. The
//! event payload is `{account_id, status, error_kind, unavailable_until}`.

use crate::error::{AnalyticsError, AnalyticsResult};
use crate::events::{self, EVENT_LOG_NOTE, EventRow, Window};
use crate::measured::{Coverage, Measured};
use crate::range::{TimeRange, seconds_between};
use crate::sql::parse_ts;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use std::collections::BTreeMap;

pub(crate) const KIND_HEALTH: &str = "account_health_changed";

/// The gateway's current view of an account, as stored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CurrentHealth {
    /// `unknown` | `healthy` | `degraded` | `unavailable`, as stored.
    pub status: String,
    pub last_success_at: Option<DateTime<Utc>>,
    pub last_error_at: Option<DateTime<Utc>>,
    pub last_error_kind: Option<String>,
    pub consecutive_failures: u64,
    /// The router will not use the account before this time.
    pub unavailable_until: Option<DateTime<Utc>>,
    /// Whether the account can serve requests at the time of the query:
    /// enabled and not inside a cooldown.
    pub usable_now: bool,
}

pub(crate) fn parse_current_health(
    health_json: &str,
    enabled: bool,
    now: DateTime<Utc>,
) -> AnalyticsResult<CurrentHealth> {
    let v: serde_json::Value = serde_json::from_str(health_json)?;
    let ts = |key: &str| -> AnalyticsResult<Option<DateTime<Utc>>> {
        v.get(key)
            .and_then(|x| x.as_str())
            .map(|s| parse_ts(s, "provider_accounts"))
            .transpose()
    };
    let unavailable_until = ts("unavailable_until")?;
    Ok(CurrentHealth {
        status: v
            .get("status")
            .and_then(|s| s.as_str())
            .unwrap_or("unknown")
            .to_string(),
        last_success_at: ts("last_success_at")?,
        last_error_at: ts("last_error_at")?,
        last_error_kind: v
            .get("last_error_kind")
            .and_then(|s| s.as_str())
            .map(str::to_string),
        consecutive_failures: v
            .get("consecutive_failures")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0),
        unavailable_until,
        usable_now: enabled && unavailable_until.is_none_or(|t| t <= now),
    })
}

/// One recorded health change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthChange {
    pub at: DateTime<Utc>,
    pub status: String,
    pub error_kind: Option<String>,
    /// Set when the change started a cooldown.
    pub unavailable_until: Option<DateTime<Utc>>,
}

/// Availability of one account over a range, from recorded health changes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Availability {
    pub account_id: String,
    /// Changes inside the range, oldest first.
    pub changes: Vec<HealthChange>,
    /// Changes in the range that started a cooldown (`unavailable_until` set).
    pub cooldowns: Measured<u64>,
    /// Seconds in the range during which the account could not be used:
    /// status `unavailable`, or inside a cooldown. Coverage is the part of the
    /// range for which the state is known (from the first recorded change
    /// onwards, up to now).
    pub unavailable_seconds: Measured<f64>,
    /// Seconds in the range with status `degraded` outside any cooldown.
    pub degraded_seconds: Measured<f64>,
}

fn change_of(e: &EventRow) -> AnalyticsResult<Option<(String, HealthChange)>> {
    let Some(account) = e.text("/account_id") else {
        return Ok(None);
    };
    let until = e
        .text("/unavailable_until")
        .map(|s| parse_ts(s, "events"))
        .transpose()?;
    Ok(Some((
        account.to_string(),
        HealthChange {
            at: e.at,
            status: e.text("/status").unwrap_or("unknown").to_string(),
            error_kind: e.text("/error_kind").map(str::to_string),
            unavailable_until: until,
        },
    )))
}

/// Every recorded health change before `end`, per account, oldest first.
pub(crate) async fn health_history(
    pool: &SqlitePool,
    end: DateTime<Utc>,
) -> AnalyticsResult<BTreeMap<String, Vec<HealthChange>>> {
    let rows = events::fetch(pool, &[KIND_HEALTH], Window::Before(end)).await?;
    let mut out: BTreeMap<String, Vec<HealthChange>> = BTreeMap::new();
    for e in &rows {
        if let Some((account, change)) = change_of(e)? {
            out.entry(account).or_default().push(change);
        }
    }
    Ok(out)
}

/// Fold an account's full change history into availability over `range`.
/// Pure: `history` must be ordered oldest first and may start before the range.
pub fn availability_from_history(
    account_id: &str,
    history: &[HealthChange],
    range: &TimeRange,
    now: DateTime<Utc>,
) -> Availability {
    // The future has not been observed.
    let observed_end = range.end.min(now);
    let window_seconds = if observed_end > range.start {
        seconds_between(range.start, observed_end)
    } else {
        0.0
    };
    let mut unavailable = 0.0;
    let mut degraded = 0.0;
    let mut known = 0.0;
    for (i, c) in history.iter().enumerate() {
        let next = history.get(i + 1).map_or(observed_end, |n| n.at);
        let from = c.at.max(range.start);
        let to = next.min(observed_end);
        if to <= from {
            continue;
        }
        known += seconds_between(from, to);
        // Blocked until the cooldown expires or, without one, for as long as
        // the status says unavailable.
        let blocked_until = match (c.unavailable_until, c.status.as_str()) {
            (Some(until), _) => until.min(to),
            (None, "unavailable") => to,
            _ => from,
        };
        let blocked = if blocked_until > from {
            seconds_between(from, blocked_until)
        } else {
            0.0
        };
        unavailable += blocked;
        if c.status == "degraded" {
            degraded += seconds_between(from, to) - blocked;
        }
    }
    let in_range: Vec<HealthChange> = history
        .iter()
        .filter(|c| range.contains(c.at))
        .cloned()
        .collect();
    let cooldowns = in_range
        .iter()
        .filter(|c| c.unavailable_until.is_some())
        .count() as u64;
    let coverage = Coverage::new(
        known.round() as u64,
        window_seconds.round() as u64,
        "seconds",
    )
    .with_note(EVENT_LOG_NOTE);
    let seconds = |value: f64| -> Measured<f64> {
        if known <= 0.0 {
            Measured::unknown_with(
                "no health change was recorded for this account before or during the range, \
                 so its state in the range is not known",
                coverage.clone(),
            )
        } else {
            let mut m = Measured::computed_with(value, coverage.clone());
            // The unobserved part of the range may hold more.
            m.lower_bound = coverage.known < coverage.total;
            m
        }
    };
    Availability {
        account_id: account_id.to_string(),
        cooldowns: Measured::computed_with(
            cooldowns,
            Coverage::complete(in_range.len() as u64, "recorded health changes")
                .with_note(EVENT_LOG_NOTE),
        ),
        unavailable_seconds: seconds(unavailable),
        degraded_seconds: seconds(degraded),
        changes: in_range,
    }
}

/// What is known about an account's provider-side limits.
///
/// The schema records no rate-limit or quota information from provider
/// responses (headers such as `x-ratelimit-remaining-*`, `retry-after`
/// values, quota endpoints). Remaining quota is therefore `Unknown`, with the
/// reason, and only the limit *signals* that are recorded are exposed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProviderLimits {
    pub account_id: String,
    pub requests_remaining: Measured<u64>,
    pub tokens_remaining: Measured<u64>,
    pub quota_remaining_usd: Measured<f64>,
    pub limit_resets_at: Measured<DateTime<Utc>>,
    /// Requests in the range the provider rejected with a rate limit.
    pub rate_limited_requests: Measured<u64>,
    /// Requests in the range the provider rejected for exhausted quota/credit.
    pub quota_exhausted_requests: Measured<u64>,
    pub last_rate_limited_at: Option<DateTime<Utc>>,
    pub last_quota_exhausted_at: Option<DateTime<Utc>>,
    /// The cooldown currently recorded by the gateway, if any.
    pub cooldown_until: Option<DateTime<Utc>>,
    /// What the gateway would have to record for the unknown fields to become known.
    pub recording_gaps: Vec<String>,
}

pub(crate) const LIMITS_UNKNOWN_REASON: &str = "the provider's remaining limits are not recorded: \
     the gateway stores no rate-limit or quota values from provider responses";

pub(crate) fn recording_gaps() -> Vec<String> {
    vec![
        "rate-limit response headers per request (remaining requests, remaining tokens, reset \
         time), e.g. a `provider_limit_observations(account_id, model_id, at, \
         requests_remaining, tokens_remaining, resets_at, source_header)` table written by \
         aai-gateway"
            .to_string(),
        "the `retry_after` value of rate-limited responses (parsed by the gateway today, not stored)"
            .to_string(),
        "balance / quota values for providers that expose a billing or credits endpoint, with the \
         time they were read"
            .to_string(),
    ]
}

pub(crate) async fn provider_limits(
    pool: &SqlitePool,
    account_id: &str,
    range: &TimeRange,
    now: DateTime<Utc>,
) -> AnalyticsResult<ProviderLimits> {
    let account = sqlx::query("SELECT health FROM provider_accounts WHERE id = ?")
        .bind(account_id)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| AnalyticsError::NotFound {
            entity: "provider account",
            id: account_id.to_string(),
        })?;
    let health: String = account.try_get("health")?;
    let current = parse_current_health(&health, true, now)?;
    let rows = sqlx::query(
        "SELECT error_kind AS kind, COUNT(*) AS n, MAX(at) AS last_at FROM model_usage
         WHERE account_id = ? AND at >= ? AND at < ? AND success = 0
           AND error_kind IN ('rate_limited', 'quota_exhausted')
         GROUP BY error_kind",
    )
    .bind(account_id)
    .bind(range.start_text())
    .bind(range.end_text())
    .fetch_all(pool)
    .await?;
    let mut rate = (0u64, None);
    let mut quota = (0u64, None);
    for r in &rows {
        let kind: String = r.try_get("kind")?;
        let n = crate::sql::get_u64(r, "n")?;
        let last = crate::sql::get_opt_ts(r, "last_at", "model_usage")?;
        if kind == "rate_limited" {
            rate = (n, last);
        } else {
            quota = (n, last);
        }
    }
    Ok(ProviderLimits {
        account_id: account_id.to_string(),
        requests_remaining: Measured::unknown(LIMITS_UNKNOWN_REASON),
        tokens_remaining: Measured::unknown(LIMITS_UNKNOWN_REASON),
        quota_remaining_usd: Measured::unknown(LIMITS_UNKNOWN_REASON),
        limit_resets_at: Measured::unknown(LIMITS_UNKNOWN_REASON),
        rate_limited_requests: Measured::count(rate.0, "requests"),
        quota_exhausted_requests: Measured::count(quota.0, "requests"),
        last_rate_limited_at: rate.1,
        last_quota_exhausted_at: quota.1,
        cooldown_until: current.unavailable_until,
        recording_gaps: recording_gaps(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::range::UtcOffset;
    use chrono::Duration;

    fn t(h: i64) -> DateTime<Utc> {
        DateTime::<Utc>::UNIX_EPOCH + Duration::days(20_000) + Duration::hours(h)
    }

    fn change(h: i64, status: &str, until: Option<i64>) -> HealthChange {
        HealthChange {
            at: t(h),
            status: status.into(),
            error_kind: None,
            unavailable_until: until.map(t),
        }
    }

    fn range(a: i64, b: i64) -> TimeRange {
        TimeRange::new(t(a), t(b), UtcOffset::UTC).unwrap()
    }

    #[test]
    fn no_history_means_unknown_not_zero_downtime() {
        let a = availability_from_history("a", &[], &range(0, 24), t(100));
        assert_eq!(a.unavailable_seconds.value, None);
        assert_eq!(a.unavailable_seconds.coverage.total, 24 * 3600);
        assert_eq!(a.cooldowns.value, Some(0));
    }

    #[test]
    fn unavailable_until_recovery_and_cooldowns_are_clipped() {
        let history = [
            change(-5, "healthy", None),
            change(2, "unavailable", None), // 2h..6h unavailable
            change(6, "healthy", None),
            change(10, "degraded", Some(11)), // cooldown 10h..11h, degraded 11h..14h
            change(14, "healthy", None),
        ];
        let a = availability_from_history("a", &history, &range(0, 24), t(100));
        assert_eq!(a.unavailable_seconds.value, Some(5.0 * 3600.0));
        assert_eq!(a.degraded_seconds.value, Some(3.0 * 3600.0));
        assert!(a.unavailable_seconds.coverage.is_complete());
        assert!(!a.unavailable_seconds.lower_bound);
        assert_eq!(a.cooldowns.value, Some(1));
        assert_eq!(a.changes.len(), 4);
    }

    #[test]
    fn state_before_first_record_is_not_assumed() {
        let history = [change(12, "unavailable", None)];
        let a = availability_from_history("a", &history, &range(0, 24), t(100));
        assert_eq!(a.unavailable_seconds.value, Some(12.0 * 3600.0));
        assert_eq!(a.unavailable_seconds.coverage.known, 12 * 3600);
        assert!(a.unavailable_seconds.lower_bound);
    }

    #[test]
    fn the_future_is_not_counted() {
        let history = [change(-1, "unavailable", None)];
        let a = availability_from_history("a", &history, &range(0, 24), t(6));
        assert_eq!(a.unavailable_seconds.value, Some(6.0 * 3600.0));
        assert_eq!(a.unavailable_seconds.coverage.total, 6 * 3600);
    }

    #[test]
    fn current_health_parses_gateway_json() {
        let now = t(0);
        let json = serde_json::json!({
            "status": "degraded", "last_success_at": null,
            "last_error_at": aai_storage::ts(t(-1)), "last_error_kind": "rate_limited",
            "last_error": "slow down", "consecutive_failures": 2,
            "unavailable_until": aai_storage::ts(t(1)),
        })
        .to_string();
        let h = parse_current_health(&json, true, now).unwrap();
        assert_eq!(h.status, "degraded");
        assert!(!h.usable_now);
        assert_eq!(h.consecutive_failures, 2);
        let h = parse_current_health("{}", true, now).unwrap();
        assert_eq!(h.status, "unknown");
        assert!(h.usable_now);
        assert!(!parse_current_health("{}", false, now).unwrap().usable_now);
    }
}
