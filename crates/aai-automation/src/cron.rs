//! Five-field cron expressions (`minute hour day-of-month month day-of-week`).
//!
//! A small in-crate implementation rather than a dependency: the scheduler
//! needs to own the daylight-saving rules (see [`crate::schedule`]), which
//! means it needs "next matching *local* minute" as a primitive, and the
//! parser itself is about a hundred lines.
//!
//! Supported per field: `*`, single values, ranges `a-b`, lists `a,b,c`, steps
//! `*/n`, `a-b/n` and `a/n` (from `a` to the maximum). Month and weekday names
//! (`jan`..`dec`, `sun`..`sat`, case-insensitive); weekday `7` is Sunday.
//! Macros: `@hourly`, `@daily`/`@midnight`, `@weekly`, `@monthly`,
//! `@yearly`/`@annually`.
//!
//! Day matching follows classic cron: when both day-of-month and day-of-week
//! are restricted, a date matching *either* fires; otherwise both must match.
//! There is no seconds field and no `L`/`W`/`#`/`?` extensions.

use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, Timelike};
use thiserror::Error;

/// How far ahead to look for a match before concluding the expression never
/// fires (covers `0 0 29 2 *`, which can be eight years away across a century).
const SEARCH_YEARS: i32 = 9;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("invalid cron expression: {0}")]
pub struct CronError(pub String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CronExpr {
    minutes: u64,
    hours: u64,
    days_of_month: u64,
    months: u64,
    days_of_week: u64,
    /// Day-of-month field began with `*` (it does not restrict the date).
    dom_any: bool,
    /// Day-of-week field began with `*`.
    dow_any: bool,
    /// Hour field began with `*`: the job is "every so often", not "at a wall-clock time".
    hour_any: bool,
}

struct FieldSpec {
    name: &'static str,
    min: u32,
    max: u32,
    names: &'static [&'static str],
    /// Value the first name maps to.
    names_from: u32,
}

const MINUTE: FieldSpec = FieldSpec {
    name: "minute",
    min: 0,
    max: 59,
    names: &[],
    names_from: 0,
};
const HOUR: FieldSpec = FieldSpec {
    name: "hour",
    min: 0,
    max: 23,
    names: &[],
    names_from: 0,
};
const DOM: FieldSpec = FieldSpec {
    name: "day of month",
    min: 1,
    max: 31,
    names: &[],
    names_from: 0,
};
const MONTH: FieldSpec = FieldSpec {
    name: "month",
    min: 1,
    max: 12,
    names: &[
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ],
    names_from: 1,
};
const DOW: FieldSpec = FieldSpec {
    name: "day of week",
    min: 0,
    max: 7,
    names: &["sun", "mon", "tue", "wed", "thu", "fri", "sat"],
    names_from: 0,
};

impl CronExpr {
    pub fn parse(src: &str) -> Result<Self, CronError> {
        let trimmed = src.trim();
        let expanded = match trimmed.to_ascii_lowercase().as_str() {
            "@hourly" => "0 * * * *",
            "@daily" | "@midnight" => "0 0 * * *",
            "@weekly" => "0 0 * * 0",
            "@monthly" => "0 0 1 * *",
            "@yearly" | "@annually" => "0 0 1 1 *",
            other if other.starts_with('@') => {
                return Err(CronError(format!("unknown macro '{trimmed}'")));
            }
            _ => trimmed,
        };
        let fields: Vec<&str> = expanded.split_whitespace().collect();
        let [minute, hour, dom, month, dow] = fields.as_slice() else {
            return Err(CronError(format!(
                "expected 5 fields (minute hour day-of-month month day-of-week), found {}",
                fields.len()
            )));
        };
        let mut days_of_week = parse_field(dow, &DOW)?;
        // 7 is an alias for Sunday.
        if days_of_week & (1 << 7) != 0 {
            days_of_week = (days_of_week & !(1 << 7)) | 1;
        }
        Ok(Self {
            minutes: parse_field(minute, &MINUTE)?,
            hours: parse_field(hour, &HOUR)?,
            days_of_month: parse_field(dom, &DOM)?,
            months: parse_field(month, &MONTH)?,
            days_of_week,
            dom_any: dom.starts_with('*'),
            dow_any: dow.starts_with('*'),
            hour_any: hour.starts_with('*'),
        })
    }

    /// True when the hour field is a wildcard, i.e. the job repeats within the
    /// day rather than being pinned to particular wall-clock hours.
    pub fn hour_is_wildcard(&self) -> bool {
        self.hour_any
    }

    fn date_matches(&self, date: NaiveDate) -> bool {
        if self.months & (1 << date.month()) == 0 {
            return false;
        }
        let dom = self.days_of_month & (1 << date.day()) != 0;
        let dow = self.days_of_week & (1 << date.weekday().num_days_from_sunday()) != 0;
        match (self.dom_any, self.dow_any) {
            (false, false) => dom || dow,
            _ => dom && dow,
        }
    }

    /// Whether the expression matches this naive (zone-less) minute.
    pub fn matches(&self, t: NaiveDateTime) -> bool {
        self.date_matches(t.date())
            && self.hours & (1 << t.hour()) != 0
            && self.minutes & (1 << t.minute()) != 0
    }

    /// The first matching minute strictly after `after`, in the same naive
    /// calendar. `None` when nothing matches within the search horizon
    /// (e.g. `0 0 30 2 *`).
    pub fn next_after(&self, after: NaiveDateTime) -> Option<NaiveDateTime> {
        let mut t = after.with_second(0)?.with_nanosecond(0)? + Duration::minutes(1);
        let last_year = t.year() + SEARCH_YEARS;
        while t.year() <= last_year {
            if self.months & (1 << t.month()) == 0 {
                let (y, m) = if t.month() == 12 {
                    (t.year() + 1, 1)
                } else {
                    (t.year(), t.month() + 1)
                };
                t = NaiveDate::from_ymd_opt(y, m, 1)?.and_hms_opt(0, 0, 0)?;
                continue;
            }
            if !self.date_matches(t.date()) {
                t = t.date().succ_opt()?.and_hms_opt(0, 0, 0)?;
                continue;
            }
            if self.hours & (1 << t.hour()) == 0 {
                t = t.with_minute(0)? + Duration::hours(1);
                continue;
            }
            if self.minutes & (1 << t.minute()) == 0 {
                t += Duration::minutes(1);
                continue;
            }
            return Some(t);
        }
        None
    }
}

fn parse_field(field: &str, spec: &FieldSpec) -> Result<u64, CronError> {
    let bad = |why: String| CronError(format!("{} field '{field}': {why}", spec.name));
    let mut bits = 0u64;
    for part in field.split(',') {
        if part.is_empty() {
            return Err(bad("empty list item".into()));
        }
        let (range, step) = match part.split_once('/') {
            Some((r, s)) => {
                let step = s
                    .parse::<u32>()
                    .map_err(|_| bad(format!("step '{s}' is not a number")))?;
                if step == 0 {
                    return Err(bad("step must be at least 1".into()));
                }
                (r, Some(step))
            }
            None => (part, None),
        };
        let (lo, hi) = if range == "*" {
            (spec.min, spec.max)
        } else if let Some((a, b)) = range.split_once('-') {
            (
                parse_value(a, spec).map_err(&bad)?,
                parse_value(b, spec).map_err(&bad)?,
            )
        } else {
            let v = parse_value(range, spec).map_err(&bad)?;
            // `a/n` means "from a to the end, every n".
            (v, if step.is_some() { spec.max } else { v })
        };
        if lo > hi {
            return Err(bad(format!("range {lo}-{hi} is backwards")));
        }
        let mut v = lo;
        while v <= hi {
            bits |= 1 << v;
            v += step.unwrap_or(1);
        }
    }
    Ok(bits)
}

fn parse_value(text: &str, spec: &FieldSpec) -> Result<u32, String> {
    let lower = text.to_ascii_lowercase();
    if let Some(i) = spec.names.iter().position(|n| *n == lower) {
        return Ok(spec.names_from + i as u32);
    }
    let v = text
        .parse::<u32>()
        .map_err(|_| format!("'{text}' is not a valid value"))?;
    if v < spec.min || v > spec.max {
        return Err(format!("{v} is outside {}-{}", spec.min, spec.max));
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dt(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    fn next(expr: &str, after: &str) -> String {
        CronExpr::parse(expr)
            .unwrap()
            .next_after(dt(after))
            .unwrap()
            .format("%Y-%m-%d %H:%M")
            .to_string()
    }

    #[test]
    fn every_minute_and_steps() {
        assert_eq!(next("* * * * *", "2026-12-17 10:00"), "2026-12-17 10:01");
        assert_eq!(next("*/15 * * * *", "2026-12-17 10:00"), "2026-12-17 10:15");
        assert_eq!(next("*/15 * * * *", "2026-12-17 10:46"), "2026-12-17 11:00");
        assert_eq!(next("5/20 * * * *", "2026-12-17 10:26"), "2026-12-17 10:45");
        assert_eq!(
            next("10-30/10 * * * *", "2026-12-17 10:30"),
            "2026-12-17 11:10"
        );
    }

    #[test]
    fn strictly_after_even_when_the_start_matches() {
        assert_eq!(next("0 9 * * *", "2026-12-17 09:00"), "2026-12-18 09:00");
        assert_eq!(next("0 9 * * *", "2026-12-17 08:59"), "2026-12-17 09:00");
        // Seconds inside the matching minute do not re-fire it.
        let after = dt("2026-12-17 09:00") + Duration::seconds(30);
        assert_eq!(
            CronExpr::parse("0 9 * * *")
                .unwrap()
                .next_after(after)
                .unwrap(),
            dt("2026-12-18 09:00")
        );
    }

    #[test]
    fn lists_ranges_and_names() {
        assert_eq!(next("0 9,17 * * *", "2026-12-17 09:00"), "2026-12-17 17:00");
        // 2026-12-17 is a Thursday.
        assert_eq!(
            next("30 8 * * mon-fri", "2026-12-18 08:30"),
            "2026-12-21 08:30"
        );
        assert_eq!(next("0 0 * * SUN", "2026-12-17 00:00"), "2026-12-20 00:00");
        assert_eq!(next("0 0 * * 7", "2026-12-17 00:00"), "2026-12-20 00:00");
        assert_eq!(
            next("0 0 1 JAN,jul *", "2026-12-17 00:00"),
            "2027-01-01 00:00"
        );
    }

    #[test]
    fn month_and_year_rollover() {
        assert_eq!(
            next("59 23 31 12 *", "2026-12-31 23:59"),
            "2027-12-31 23:59"
        );
        assert_eq!(
            next("0 0 31 * *", "2026-01-31 00:00"),
            "2026-03-31 00:00",
            "February and 30-day months are skipped"
        );
        assert_eq!(next("0 0 1 * *", "2026-12-01 00:00"), "2027-01-01 00:00");
    }

    #[test]
    fn leap_day() {
        assert_eq!(next("0 12 29 2 *", "2026-12-17 00:00"), "2028-02-29 12:00");
        assert_eq!(next("0 12 29 2 *", "2028-02-29 12:00"), "2032-02-29 12:00");
        // 2100 is not a leap year: the gap from 2096 is eight years.
        assert_eq!(next("0 12 29 2 *", "2096-02-29 12:00"), "2104-02-29 12:00");
    }

    #[test]
    fn day_of_month_or_day_of_week_when_both_are_restricted() {
        // The 13th OR any Friday. From Thu 2026-12-17: Friday the 18th comes first.
        assert_eq!(next("0 0 13 * fri", "2026-12-17 00:00"), "2026-12-18 00:00");
        // From Sat 2027-01-09 the 13th (a Wednesday) comes before the next Friday (15th).
        assert_eq!(next("0 0 13 * fri", "2027-01-09 00:00"), "2027-01-13 00:00");
        // With a wildcard day-of-month only the weekday restricts.
        assert_eq!(next("0 0 * * fri", "2027-01-09 00:00"), "2027-01-15 00:00");
        // `*/2` still counts as a wildcard field (classic cron behaviour): both must match.
        assert_eq!(
            next("0 0 */2 * fri", "2027-01-09 00:00"),
            "2027-01-15 00:00"
        );
    }

    #[test]
    fn macros() {
        assert_eq!(next("@hourly", "2026-12-17 10:20"), "2026-12-17 11:00");
        assert_eq!(next("@daily", "2026-12-17 10:20"), "2026-12-18 00:00");
        assert_eq!(next("@weekly", "2026-12-17 10:20"), "2026-12-20 00:00");
        assert_eq!(next("@monthly", "2026-12-17 10:20"), "2027-01-01 00:00");
        assert_eq!(next("@yearly", "2026-12-17 10:20"), "2027-01-01 00:00");
    }

    #[test]
    fn impossible_dates_never_fire() {
        assert_eq!(
            CronExpr::parse("0 0 30 2 *")
                .unwrap()
                .next_after(dt("2026-01-01 00:00")),
            None
        );
        assert_eq!(
            CronExpr::parse("0 0 31 4,6,9,11 *")
                .unwrap()
                .next_after(dt("2026-01-01 00:00")),
            None
        );
    }

    #[test]
    fn rejects_malformed_expressions() {
        for bad in [
            "",
            "* * * *",
            "* * * * * *",
            "60 * * * *",
            "* 24 * * *",
            "* * 0 * *",
            "* * 32 * *",
            "* * * 13 *",
            "* * * * 8",
            "*/0 * * * *",
            "5-1 * * * *",
            "a * * * *",
            "1,,2 * * * *",
            "1- * * * *",
            "*/x * * * *",
            "* * * foo *",
            "@fortnightly",
            "-1 * * * *",
        ] {
            assert!(CronExpr::parse(bad).is_err(), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn matches_agrees_with_next_after() {
        let e = CronExpr::parse("*/7 3-5 * * 1,3").unwrap();
        let mut t = dt("2026-12-01 00:00");
        for _ in 0..50 {
            let n = e.next_after(t).unwrap();
            assert!(e.matches(n));
            // Nothing between t and n matches.
            let mut probe = t + Duration::minutes(1);
            let mut checked = 0;
            while probe < n && checked < 3000 {
                assert!(!e.matches(probe), "{probe} matched before {n}");
                probe += Duration::minutes(1);
                checked += 1;
            }
            t = n;
        }
    }

    #[test]
    fn hour_wildcard_flag() {
        assert!(CronExpr::parse("*/5 * * * *").unwrap().hour_is_wildcard());
        assert!(CronExpr::parse("0 */2 * * *").unwrap().hour_is_wildcard());
        assert!(!CronExpr::parse("0 2 * * *").unwrap().hour_is_wildcard());
    }
}
