//! Usage windows a vendor CLI reports in its own documented output, and
//! nothing else: no credential file is read and no endpoint is called. A
//! field the CLI did not send stays `None` ("not available"); nothing is
//! estimated.
//!
//! * Claude Code `stream-json`: `{"type":"rate_limit_event","rate_limit_info":
//!   {"status":"allowed"|"allowed_warning"|"rejected","resetsAt":<unix s>,
//!   "rateLimitType":"five_hour"|"seven_day"|...,"utilization":<0..1>}}`.
//! * Codex `exec --json`: a `rate_limits` object (at the top level or inside
//!   `msg` / `payload` / `info`) with `primary` / `secondary` windows of
//!   `used_percent`, `window_minutes` and `resets_at` (unix s) or
//!   `resets_in_seconds`.

use super::{cut, str_field};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One usage window as the CLI reported it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageWindow {
    /// The vendor's name for the window (`five_hour`, `seven_day`,
    /// `primary (300 min)`, ...).
    pub window: String,
    /// Share of the window used, 0 to 100, when the CLI said.
    pub used_percent: Option<f64>,
    /// When the window resets (RFC 3339), when the CLI said.
    pub resets_at: Option<DateTime<Utc>>,
    /// The CLI says the limit is reached.
    pub limited: bool,
}

fn unix(v: &Value) -> Option<DateTime<Utc>> {
    let secs = v.as_i64().or_else(|| v.as_f64().map(|f| f as i64))?;
    DateTime::from_timestamp(secs, 0)
}

fn percent(v: Option<&Value>, scale: f64) -> Option<f64> {
    let p = v?.as_f64()? * scale;
    (0.0..=100.0).contains(&p).then_some(p)
}

/// A Claude Code `rate_limit_event` line.
pub(super) fn claude(v: &Value) -> Option<UsageWindow> {
    let info = v.get("rate_limit_info")?;
    let status = str_field(info, "status");
    Some(UsageWindow {
        window: cut(str_field(info, "rateLimitType").unwrap_or("usage")),
        // `utilization` is a fraction; anything outside 0..1 is not trusted.
        used_percent: percent(info.get("utilization"), 100.0),
        resets_at: info.get("resetsAt").and_then(unix),
        limited: status == Some("rejected"),
    })
}

/// The `rate_limits` windows of a Codex JSON line, if it has any.
pub(super) fn codex(v: &Value, now: DateTime<Utc>) -> Vec<UsageWindow> {
    let limits = ["msg", "payload", "info"]
        .iter()
        .filter_map(|k| v.get(k))
        .chain(std::iter::once(v))
        .find_map(|o| o.get("rate_limits"));
    let Some(limits) = limits else {
        return Vec::new();
    };
    ["primary", "secondary"]
        .iter()
        .filter_map(|name| {
            let w = limits.get(name)?;
            let used_percent = percent(w.get("used_percent"), 1.0);
            let resets_at = w.get("resets_at").and_then(unix).or_else(|| {
                let secs = w.get("resets_in_seconds")?.as_i64()?;
                Some(now + chrono::Duration::seconds(secs))
            });
            let window = match w.get("window_minutes").and_then(Value::as_u64) {
                Some(m) => format!("{name} ({m} min)"),
                None => (*name).to_string(),
            };
            Some(UsageWindow {
                window,
                limited: used_percent.is_some_and(|p| p >= 100.0),
                used_percent,
                resets_at,
            })
        })
        .collect()
}

/// The last report of each window, in the order windows first appeared.
pub fn latest_windows<'a>(windows: impl IntoIterator<Item = &'a UsageWindow>) -> Vec<UsageWindow> {
    let mut out: Vec<UsageWindow> = Vec::new();
    for w in windows {
        match out.iter_mut().find(|o| o.window == w.window) {
            Some(o) => *o = w.clone(),
            None => out.push(w.clone()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn claude_events_give_only_what_they_carry() {
        let w = claude(&json!({"type":"rate_limit_event","rate_limit_info":{
            "status":"allowed_warning","resetsAt":1766156400,"rateLimitType":"five_hour","utilization":0.83}}))
        .unwrap();
        assert_eq!(w.window, "five_hour");
        assert!((w.used_percent.unwrap() - 83.0).abs() < 1e-9);
        assert_eq!(w.resets_at.unwrap().timestamp(), 1_766_156_400);
        assert!(!w.limited);

        let bare =
            claude(&json!({"type":"rate_limit_event","rate_limit_info":{"status":"rejected"}}))
                .unwrap();
        assert_eq!(
            bare.used_percent, None,
            "no utilization sent: not available"
        );
        assert_eq!(bare.resets_at, None);
        assert!(bare.limited);

        let odd = claude(&json!({"type":"rate_limit_event","rate_limit_info":{"utilization":7}}))
            .unwrap();
        assert_eq!(odd.used_percent, None, "out of range is not trusted");
    }

    #[test]
    fn codex_windows_are_read_where_the_cli_puts_them() {
        let now = DateTime::from_timestamp(1_766_000_000, 0).unwrap();
        let line = json!({"type":"token_count","msg":{"rate_limits":{
            "primary":{"used_percent":100.0,"window_minutes":300,"resets_in_seconds":600},
            "secondary":{"used_percent":12.5,"window_minutes":10080,"resets_at":1766500000}}}});
        let w = codex(&line, now);
        assert_eq!(w.len(), 2);
        assert_eq!(w[0].window, "primary (300 min)");
        assert!(w[0].limited);
        assert_eq!(w[0].resets_at.unwrap().timestamp(), 1_766_000_600);
        assert_eq!(w[1].window, "secondary (10080 min)");
        assert!(!w[1].limited);
        assert!(codex(&json!({"type":"message","text":"hi"}), now).is_empty());
    }

    #[test]
    fn the_latest_report_of_each_window_wins() {
        let a = |p: f64| UsageWindow {
            window: "five_hour".into(),
            used_percent: Some(p),
            resets_at: None,
            limited: false,
        };
        let b = UsageWindow {
            window: "seven_day".into(),
            ..a(1.0)
        };
        let all = [a(10.0), b.clone(), a(40.0)];
        let latest = latest_windows(all.iter());
        assert_eq!(latest, vec![a(40.0), b]);
    }

    #[test]
    fn a_rejected_claude_window_is_also_a_limit_and_stops_the_run() {
        use crate::spec::OutputFormat::ClaudeStreamJson;
        let line = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","resetsAt":1766156400,"rateLimitType":"five_hour"}}"#;
        let events = super::super::parse_output(ClaudeStreamJson, line);
        let limit = super::super::first_limit(&events).expect("a limit");
        assert_eq!(limit.category, "rate_limit");
        assert_eq!(super::super::usage_windows(&events).len(), 1);
        assert!(super::super::limit_in_line(ClaudeStreamJson, line).is_some());

        let allowed = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","rateLimitType":"five_hour"}}"#;
        assert!(super::super::limit_in_line(ClaudeStreamJson, allowed).is_none());
    }
}
