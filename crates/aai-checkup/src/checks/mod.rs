//! The check groups. Each reads state and returns findings, or an error that
//! the runner turns into one "could not check" finding for the group.

pub(crate) mod backup;
pub(crate) mod bridge;
pub(crate) mod costs;
pub(crate) mod health;
pub(crate) mod mcp;
pub(crate) mod org;
pub(crate) mod security;
pub(crate) mod skills;

use crate::CheckupConfig;
use chrono::{DateTime, Utc};
use sqlx::SqlitePool;
use std::path::Path;

/// What every check reads from.
pub(crate) struct Ctx<'a> {
    pub pool: &'a SqlitePool,
    pub config: &'a CheckupConfig,
    pub now: DateTime<Utc>,
    pub home: Option<&'a Path>,
}

impl Ctx<'_> {
    /// `now - duration` in the stored timestamp format.
    pub fn since(&self, d: chrono::Duration) -> String {
        aai_storage::ts(self.now - d)
    }
}

/// "3 days", "1 hour", "45 minutes".
pub(crate) fn age(d: chrono::Duration) -> String {
    let plural = |n: i64, unit: &str| format!("{n} {unit}{}", if n == 1 { "" } else { "s" });
    if d.num_days() >= 1 {
        plural(d.num_days(), "day")
    } else if d.num_hours() >= 1 {
        plural(d.num_hours(), "hour")
    } else {
        plural(d.num_minutes().max(0), "minute")
    }
}

/// Dollar amount for display. Costs are recorded figures, never estimates.
pub(crate) fn usd(v: f64) -> String {
    format!("${v:.2}")
}

/// A display text cut to `max` characters.
pub(crate) fn short(s: &str, max: usize) -> String {
    let trimmed = s.trim();
    if trimmed.chars().count() <= max {
        trimmed.to_string()
    } else {
        let cut: String = trimmed.chars().take(max).collect();
        format!("{}…", cut.trim_end())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ages_read_naturally() {
        assert_eq!(age(chrono::Duration::days(1)), "1 day");
        assert_eq!(age(chrono::Duration::hours(30)), "1 day");
        assert_eq!(age(chrono::Duration::hours(5)), "5 hours");
        assert_eq!(age(chrono::Duration::minutes(1)), "1 minute");
        assert_eq!(age(chrono::Duration::seconds(-5)), "0 minutes");
    }

    #[test]
    fn short_cuts_on_characters() {
        assert_eq!(short("  hello ", 10), "hello");
        assert_eq!(short("äbcdef", 3), "äbc…");
    }
}
