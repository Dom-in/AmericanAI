//! Schedules: cron expressions and simple presets, evaluated in a named time zone.
//!
//! ## Time zones and daylight saving
//!
//! Wall-clock schedules ("daily at 09:00") are evaluated in the schedule's IANA
//! zone, so they stay at 09:00 local time all year. Two days a year need rules:
//!
//! * **Spring forward (a local hour does not exist).** A job pinned to a
//!   wall-clock time inside the gap fires once, at the instant the gap ends
//!   (02:30 on such a day fires at 03:00). Jobs with a wildcard hour field
//!   simply have no occurrences inside the gap.
//! * **Fall back (a local hour happens twice).** A job pinned to a wall-clock
//!   time fires once, on the first occurrence. Jobs with a wildcard hour field
//!   (`*/15 * * * *`) keep their rhythm and fire in both passes.
//!
//! Interval presets (`every_minutes`, `every_hours`) are fixed intervals
//! anchored to the Unix epoch, independent of zone and daylight saving.

use crate::cron::CronExpr;
use chrono::{DateTime, Duration, LocalResult, NaiveDateTime, TimeZone, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Upper bound on cron candidates examined per `next_after` call.
const MAX_CANDIDATES: usize = 4096;
/// Longest daylight-saving shift we look back/forward across.
const MAX_SHIFT_HOURS: i64 = 3;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{0}")]
pub struct ScheduleError(pub String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Weekday {
    Mon,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
    Sun,
}

impl Weekday {
    fn cron_number(self) -> u32 {
        match self {
            Weekday::Sun => 0,
            Weekday::Mon => 1,
            Weekday::Tue => 2,
            Weekday::Wed => 3,
            Weekday::Thu => 4,
            Weekday::Fri => 5,
            Weekday::Sat => 6,
        }
    }
}

/// What to do when the app was not running at a scheduled time.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissedRunPolicy {
    /// Forget missed occurrences; wait for the next one.
    Skip,
    /// Run once to catch up, however many occurrences were missed. Never a backlog.
    #[default]
    RunOnce,
}

/// When a schedule fires.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ScheduleSpec {
    /// Five-field cron expression, see [`crate::cron`].
    Cron { expression: String },
    /// Every N minutes (1..=1440), on a fixed interval.
    EveryMinutes { minutes: u32 },
    /// Every N hours (1..=168), on the hour (UTC), on a fixed interval.
    EveryHours { hours: u32 },
    /// Every day at `HH:MM` local time.
    DailyAt { time: String },
    /// Monday to Friday at `HH:MM` local time.
    Weekdays { time: String },
    /// On the given weekdays at `HH:MM` local time.
    Weekly { days: Vec<Weekday>, time: String },
}

/// A schedule as stored in a workflow definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Schedule {
    #[serde(flatten)]
    pub spec: ScheduleSpec,
    /// IANA zone name (`Europe/Warsaw`, `America/New_York`, `UTC`).
    #[serde(default = "default_timezone")]
    pub timezone: String,
    #[serde(default)]
    pub missed: MissedRunPolicy,
}

fn default_timezone() -> String {
    "UTC".to_string()
}

impl Schedule {
    pub fn new(spec: ScheduleSpec) -> Self {
        Self {
            spec,
            timezone: default_timezone(),
            missed: MissedRunPolicy::default(),
        }
    }

    pub fn cron(expression: impl Into<String>) -> Self {
        Self::new(ScheduleSpec::Cron {
            expression: expression.into(),
        })
    }

    pub fn daily_at(time: impl Into<String>) -> Self {
        Self::new(ScheduleSpec::DailyAt { time: time.into() })
    }

    pub fn in_timezone(mut self, tz: impl Into<String>) -> Self {
        self.timezone = tz.into();
        self
    }

    pub fn on_missed(mut self, policy: MissedRunPolicy) -> Self {
        self.missed = policy;
        self
    }

    /// Validate and turn into something that can compute fire times.
    pub fn compile(&self) -> Result<CompiledSchedule, ScheduleError> {
        let tz: Tz = self.timezone.parse().map_err(|_| {
            ScheduleError(format!(
                "unknown time zone '{}' (use an IANA name such as Europe/Warsaw)",
                self.timezone
            ))
        })?;
        let cron = |expr: String| {
            CronExpr::parse(&expr)
                .map(Rule::Cron)
                .map_err(|e| ScheduleError(e.to_string()))
        };
        let rule = match &self.spec {
            ScheduleSpec::Cron { expression } => cron(expression.clone())?,
            ScheduleSpec::EveryMinutes { minutes } => {
                if !(1..=1440).contains(minutes) {
                    return Err(ScheduleError(
                        "every_minutes must be between 1 and 1440".into(),
                    ));
                }
                Rule::Interval {
                    seconds: i64::from(*minutes) * 60,
                }
            }
            ScheduleSpec::EveryHours { hours } => {
                if !(1..=168).contains(hours) {
                    return Err(ScheduleError(
                        "every_hours must be between 1 and 168".into(),
                    ));
                }
                Rule::Interval {
                    seconds: i64::from(*hours) * 3600,
                }
            }
            ScheduleSpec::DailyAt { time } => {
                let (h, m) = parse_time(time)?;
                cron(format!("{m} {h} * * *"))?
            }
            ScheduleSpec::Weekdays { time } => {
                let (h, m) = parse_time(time)?;
                cron(format!("{m} {h} * * 1-5"))?
            }
            ScheduleSpec::Weekly { days, time } => {
                let (h, m) = parse_time(time)?;
                if days.is_empty() {
                    return Err(ScheduleError(
                        "weekly schedule needs at least one day".into(),
                    ));
                }
                let list = days
                    .iter()
                    .map(|d| d.cron_number().to_string())
                    .collect::<Vec<_>>()
                    .join(",");
                cron(format!("{m} {h} * * {list}"))?
            }
        };
        let compiled = CompiledSchedule { rule, tz };
        // An expression like `0 0 30 2 *` parses but can never fire.
        if compiled
            .next_after(DateTime::<Utc>::UNIX_EPOCH + Duration::days(365 * 56))
            .is_none()
        {
            return Err(ScheduleError("schedule never fires".into()));
        }
        Ok(compiled)
    }
}

fn parse_time(s: &str) -> Result<(u32, u32), ScheduleError> {
    let bad = || ScheduleError(format!("time '{s}' must be HH:MM (24-hour)"));
    let (h, m) = s.trim().split_once(':').ok_or_else(bad)?;
    if h.is_empty()
        || h.len() > 2
        || m.len() != 2
        || !h.bytes().chain(m.bytes()).all(|b| b.is_ascii_digit())
    {
        return Err(bad());
    }
    let (h, m) = (
        h.parse::<u32>().map_err(|_| bad())?,
        m.parse::<u32>().map_err(|_| bad())?,
    );
    if h > 23 || m > 59 {
        return Err(bad());
    }
    Ok((h, m))
}

#[derive(Debug, Clone)]
enum Rule {
    Cron(CronExpr),
    Interval { seconds: i64 },
}

#[derive(Debug, Clone)]
pub struct CompiledSchedule {
    rule: Rule,
    tz: Tz,
}

impl CompiledSchedule {
    /// The first fire time strictly after `after`.
    pub fn next_after(&self, after: DateTime<Utc>) -> Option<DateTime<Utc>> {
        match &self.rule {
            Rule::Interval { seconds } => {
                let slot = after.timestamp().div_euclid(*seconds) + 1;
                DateTime::<Utc>::from_timestamp(slot.checked_mul(*seconds)?, 0)
            }
            Rule::Cron(cron) => self.next_cron(cron, after),
        }
    }

    fn next_cron(&self, cron: &CronExpr, after: DateTime<Utc>) -> Option<DateTime<Utc>> {
        // Start a little before `after` in local time: during a fall-back
        // overlap the local clock repeats, so local times "before" the current
        // one can still lie in the future. Candidates are filtered by their
        // real instant below.
        let mut cursor =
            after.with_timezone(&self.tz).naive_local() - Duration::hours(MAX_SHIFT_HOURS);
        // Earliest second-pass instant seen inside a fall-back overlap. Local
        // candidates arrive in increasing wall-clock order, but inside an
        // overlap a later wall-clock time on the first pass is still earlier
        // than any second-pass instant, so a second-pass hit is only returned
        // once no first-pass candidate can beat it.
        let mut second_pass: Option<DateTime<Utc>> = None;
        for _ in 0..MAX_CANDIDATES {
            let candidate = cron.next_after(cursor)?;
            cursor = candidate;
            let instant = match self.tz.from_local_datetime(&candidate) {
                LocalResult::Ambiguous(first, second) => {
                    let (first, second) = (first.with_timezone(&Utc), second.with_timezone(&Utc));
                    if first > after {
                        return Some(first);
                    }
                    if cron.hour_is_wildcard() && second > after && second_pass.is_none() {
                        second_pass = Some(second);
                    }
                    continue;
                }
                LocalResult::Single(t) => Some(t.with_timezone(&Utc)),
                LocalResult::None if cron.hour_is_wildcard() => None,
                LocalResult::None => self.gap_end(candidate),
            };
            // Outside the overlap: anything pending from it comes first.
            if second_pass.is_some() {
                return second_pass;
            }
            if let Some(t) = instant
                && t > after
            {
                return Some(t);
            }
        }
        second_pass
    }

    /// The first real instant at or after a local time that does not exist.
    fn gap_end(&self, missing: NaiveDateTime) -> Option<DateTime<Utc>> {
        let mut probe = missing;
        for _ in 0..(MAX_SHIFT_HOURS * 60) {
            probe += Duration::minutes(1);
            match self.tz.from_local_datetime(&probe) {
                LocalResult::Single(t) | LocalResult::Ambiguous(t, _) => {
                    return Some(t.with_timezone(&Utc));
                }
                LocalResult::None => {}
            }
        }
        None
    }

    /// Every fire time in `(from, to]`, at most `limit` of them.
    pub fn between(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
        limit: usize,
    ) -> Vec<DateTime<Utc>> {
        let mut out = Vec::new();
        let mut cursor = from;
        while out.len() < limit {
            match self.next_after(cursor) {
                Some(t) if t <= to => {
                    out.push(t);
                    cursor = t;
                }
                _ => break,
            }
        }
        out
    }
}

#[cfg(test)]
#[path = "schedule_tests.rs"]
mod tests;
