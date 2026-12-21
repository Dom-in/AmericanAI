//! Subscription headroom (FG-07), only as the vendor's CLI itself reported
//! it in its documented output during a run: Claude Code's rate-limit
//! events, Codex's `rate_limits` windows, or a reported "limit reached
//! until ...". AmericanAI never reads the CLI's token files, never calls a
//! private endpoint and never estimates: with no report, headroom is "not
//! available".
//!
//! When the last report says a window is used up until a reset time, work
//! for that agent waits for the reset. It is never moved to another
//! account or login of the same vendor to get around the limit.

use aai_core::CoreResult;
use aai_extagent::chat::{ChatEnd, ChatReport};
use aai_extagent::{ExternalRunReport, UsageWindow};
use aai_storage::Db;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// What the CLI last reported about its usage windows, and when.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ObservedUsage {
    pub observed_at: DateTime<Utc>,
    pub windows: Vec<UsageWindow>,
}

fn key(agent: &str) -> String {
    format!("ext_agent.usage.{agent}")
}

/// A reset time the vendor reported in its limit notice.
pub(crate) fn reported_reset(text: &str) -> Option<DateTime<Utc>> {
    let text = text.trim();
    if let Ok(t) = DateTime::parse_from_rfc3339(text) {
        return Some(t.with_timezone(&Utc));
    }
    text.parse::<i64>()
        .ok()
        .and_then(|s| DateTime::from_timestamp(s, 0))
}

/// The windows a finished run reported. A usage-limit notice without
/// windows is kept as one "limit" window with the reported reset.
pub(crate) fn from_report(report: &ExternalRunReport) -> Vec<UsageWindow> {
    let windows = report.usage_windows.clone();
    match &report.handover {
        Some(h) if h.notice.category == "rate_limit" => {
            with_limit(windows, h.notice.resets_at.as_deref())
        }
        _ => windows,
    }
}

/// The windows a chat answer reported, kept by the same rule.
pub(crate) fn from_chat(report: &ChatReport) -> Vec<UsageWindow> {
    let windows = report.usage_windows.clone();
    match &report.end {
        ChatEnd::LimitReached { resets_at } => with_limit(windows, resets_at.as_deref()),
        _ => windows,
    }
}

fn with_limit(mut windows: Vec<UsageWindow>, resets_at: Option<&str>) -> Vec<UsageWindow> {
    if !windows.iter().any(|w| w.limited) {
        windows.push(UsageWindow {
            window: "limit".into(),
            used_percent: None,
            resets_at: resets_at.and_then(reported_reset),
            limited: true,
        });
    }
    windows
}

/// Keep what a run reported. A run that reported nothing leaves the last
/// observation as it was (with its time), rather than claiming headroom.
pub(crate) async fn record(db: &Db, agent: &str, windows: Vec<UsageWindow>) -> CoreResult<()> {
    if windows.is_empty() {
        return Ok(());
    }
    let seen = ObservedUsage {
        observed_at: Utc::now(),
        windows,
    };
    db.settings().set(&key(agent), &seen).await?;
    Ok(())
}

pub(crate) async fn observed(db: &Db, agent: &str) -> CoreResult<Option<ObservedUsage>> {
    Ok(db.settings().get::<ObservedUsage>(&key(agent)).await?)
}

/// A window the last report said is used up, with its reset still ahead.
pub(crate) fn waiting_for_reset(
    seen: &ObservedUsage,
    now: DateTime<Utc>,
) -> Option<(&UsageWindow, DateTime<Utc>)> {
    seen.windows
        .iter()
        .filter(|w| w.limited)
        .filter_map(|w| w.resets_at.filter(|t| *t > now).map(|t| (w, t)))
        .max_by_key(|(_, t)| *t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(limited: bool, resets_in_h: Option<i64>) -> UsageWindow {
        UsageWindow {
            window: "five_hour".into(),
            used_percent: None,
            resets_at: resets_in_h.map(|h| Utc::now() + chrono::Duration::hours(h)),
            limited,
        }
    }

    #[test]
    fn only_a_reported_future_reset_holds_work() {
        let now = Utc::now();
        let seen = |w: Vec<UsageWindow>| ObservedUsage {
            observed_at: now,
            windows: w,
        };
        assert!(waiting_for_reset(&seen(vec![window(true, Some(2))]), now).is_some());
        assert!(
            waiting_for_reset(&seen(vec![window(true, Some(-1))]), now).is_none(),
            "reset passed"
        );
        assert!(
            waiting_for_reset(&seen(vec![window(true, None)]), now).is_none(),
            "no reset reported"
        );
        assert!(waiting_for_reset(&seen(vec![window(false, Some(2))]), now).is_none());
    }

    #[test]
    fn vendor_reset_times_are_read_only_when_they_are_times() {
        assert!(reported_reset("2026-12-19T15:00:00Z").is_some());
        assert_eq!(
            reported_reset("1766156400").map(|t| t.timestamp()),
            Some(1_766_156_400)
        );
        assert_eq!(reported_reset("in about 3 hours"), None);
    }
}
