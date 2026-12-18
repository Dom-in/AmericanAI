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
#[path = "cron_tests.rs"]
mod tests;
