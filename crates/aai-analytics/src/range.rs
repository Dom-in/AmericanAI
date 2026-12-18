//! Time ranges and bucketing, in the user's fixed UTC offset.
//!
//! Stored timestamps are UTC. A "day" on a dashboard is the user's day, so
//! ranges and buckets are aligned to a fixed offset from UTC ([`UtcOffset`]).
//! Offsets are DST-free by design: the caller passes the offset that applies,
//! and this crate never guesses time-zone rules.
//!
//! Weeks start on Monday.

use crate::error::{AnalyticsError, AnalyticsResult};
use chrono::{DateTime, Datelike, Duration, FixedOffset, NaiveDate, NaiveDateTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};

/// The most buckets a single series may contain.
pub const MAX_BUCKETS: usize = 5_000;

/// Minutes east of UTC, e.g. `330` for UTC+05:30, `-480` for UTC-08:00.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct UtcOffset(i32);

impl UtcOffset {
    pub const UTC: UtcOffset = UtcOffset(0);

    /// Offsets beyond UTC-12:00 .. UTC+14:00 do not exist and are rejected.
    pub fn from_minutes(minutes: i32) -> AnalyticsResult<Self> {
        if (-12 * 60..=14 * 60).contains(&minutes) {
            Ok(Self(minutes))
        } else {
            Err(AnalyticsError::invalid(format!(
                "UTC offset of {minutes} minutes is outside -12:00..=+14:00"
            )))
        }
    }

    pub fn minutes(self) -> i32 {
        self.0
    }

    fn fixed(self) -> FixedOffset {
        // Validated at construction; `east_opt` only fails beyond +-24h.
        FixedOffset::east_opt(self.0 * 60).unwrap_or_else(|| Utc.fix())
    }

    /// Wall-clock time at this offset.
    pub fn local(self, t: DateTime<Utc>) -> NaiveDateTime {
        t.with_timezone(&self.fixed()).naive_local()
    }

    /// The instant at which the wall clock at this offset shows `local`.
    pub fn to_utc(self, local: NaiveDateTime) -> DateTime<Utc> {
        Utc.from_utc_datetime(&(local - Duration::minutes(i64::from(self.0))))
    }

    /// SQLite date modifier that shifts a UTC timestamp to this offset.
    pub(crate) fn sqlite_modifier(self) -> String {
        format!("{:+} minutes", self.0)
    }

    /// "+05:30"
    pub fn label(self) -> String {
        let sign = if self.0 < 0 { '-' } else { '+' };
        let m = self.0.abs();
        format!("{sign}{:02}:{:02}", m / 60, m % 60)
    }
}

use chrono::Offset as _;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RangePreset {
    Today,
    Yesterday,
    Last24Hours,
    Last7Days,
    Last30Days,
    Last90Days,
    ThisWeek,
    LastWeek,
    ThisMonth,
    LastMonth,
    /// Everything recorded up to now.
    AllTime,
}

/// A requested range, before it is pinned to concrete instants.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Range {
    Preset {
        preset: RangePreset,
    },
    /// `start` inclusive, `end` exclusive.
    Custom {
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    },
}

impl From<RangePreset> for Range {
    fn from(preset: RangePreset) -> Self {
        Range::Preset { preset }
    }
}

/// A concrete half-open interval `[start, end)` plus the offset in which its
/// days, weeks and months are understood.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimeRange {
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    pub offset: UtcOffset,
    /// The range has no real beginning ("all time"): `start` is the epoch and
    /// series begin at the first bucket that holds data.
    #[serde(default)]
    pub open_start: bool,
}

impl Range {
    /// Pin the range to instants, given the current time and the user's offset.
    pub fn resolve(self, now: DateTime<Utc>, offset: UtcOffset) -> AnalyticsResult<TimeRange> {
        let day = Duration::days(1);
        let today = Bucket::Day.floor(now, offset);
        let week = Bucket::Week.floor(now, offset);
        let month = Bucket::Month.floor(now, offset);
        let (start, end, open_start) = match self {
            Range::Custom { start, end } => {
                if end <= start {
                    return Err(AnalyticsError::invalid(format!(
                        "range end {end} is not after its start {start}"
                    )));
                }
                (start, end, false)
            }
            Range::Preset { preset } => match preset {
                RangePreset::Today => (today, today + day, false),
                RangePreset::Yesterday => (today - day, today, false),
                RangePreset::Last24Hours => (now - day, now, false),
                RangePreset::Last7Days => (today - day * 6, today + day, false),
                RangePreset::Last30Days => (today - day * 29, today + day, false),
                RangePreset::Last90Days => (today - day * 89, today + day, false),
                RangePreset::ThisWeek => (week, week + day * 7, false),
                RangePreset::LastWeek => (week - day * 7, week, false),
                RangePreset::ThisMonth => (month, Bucket::Month.next(month, offset), false),
                RangePreset::LastMonth => (Bucket::Month.floor(month - day, offset), month, false),
                RangePreset::AllTime => (DateTime::<Utc>::UNIX_EPOCH, now, true),
            },
        };
        Ok(TimeRange {
            start,
            end,
            offset,
            open_start,
        })
    }
}

impl TimeRange {
    pub fn new(
        start: DateTime<Utc>,
        end: DateTime<Utc>,
        offset: UtcOffset,
    ) -> AnalyticsResult<Self> {
        Range::Custom { start, end }.resolve(start, offset)
    }

    pub fn contains(&self, t: DateTime<Utc>) -> bool {
        t >= self.start && t < self.end
    }

    pub fn seconds(&self) -> f64 {
        seconds_between(self.start, self.end)
    }

    /// Length of the overlap of `[from, to)` with this range, in seconds.
    pub fn overlap_seconds(&self, from: DateTime<Utc>, to: DateTime<Utc>) -> f64 {
        let a = from.max(self.start);
        let b = to.min(self.end);
        if b > a { seconds_between(a, b) } else { 0.0 }
    }

    pub(crate) fn start_text(&self) -> String {
        aai_storage::ts(self.start)
    }

    pub(crate) fn end_text(&self) -> String {
        aai_storage::ts(self.end)
    }

    /// "2026-03-01 00:00 to 2026-04-01 00:00 (UTC+01:00)", in the range's offset.
    pub fn label(&self) -> String {
        let f = |t: DateTime<Utc>| self.offset.local(t).format("%Y-%m-%d %H:%M").to_string();
        let start = if self.open_start {
            "the first record".to_string()
        } else {
            f(self.start)
        };
        format!("{start} to {} (UTC{})", f(self.end), self.offset.label())
    }
}

pub(crate) fn seconds_between(a: DateTime<Utc>, b: DateTime<Utc>) -> f64 {
    (b - a).num_microseconds().map_or_else(
        || (b - a).num_seconds() as f64,
        |us| us as f64 / 1_000_000.0,
    )
}

/// Granularity of a time series.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Bucket {
    Hour,
    Day,
    Week,
    Month,
}

/// One slot of a series: `[start, end)` and its stable key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BucketSpan {
    /// Local wall-clock key: `2026-03-09T14` (hour), `2026-03-09` (day, or the
    /// Monday of a week), `2026-03` (month).
    pub key: String,
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
}

impl Bucket {
    /// Start of the bucket containing `t`.
    pub fn floor(self, t: DateTime<Utc>, offset: UtcOffset) -> DateTime<Utc> {
        let local = offset.local(t);
        let date = local.date();
        let midnight = |d: NaiveDate| d.and_time(chrono::NaiveTime::MIN);
        let floored = match self {
            Bucket::Hour => {
                let secs = i64::from(chrono::Timelike::num_seconds_from_midnight(&local.time()));
                midnight(date) + Duration::seconds(secs - secs % 3600)
            }
            Bucket::Day => midnight(date),
            Bucket::Week => {
                midnight(date - Duration::days(i64::from(date.weekday().num_days_from_monday())))
            }
            Bucket::Month => midnight(date.with_day(1).unwrap_or(date)),
        };
        offset.to_utc(floored)
    }

    /// Start of the bucket after the one starting at `bucket_start`.
    pub fn next(self, bucket_start: DateTime<Utc>, offset: UtcOffset) -> DateTime<Utc> {
        match self {
            Bucket::Hour => bucket_start + Duration::hours(1),
            Bucket::Day => bucket_start + Duration::days(1),
            Bucket::Week => bucket_start + Duration::days(7),
            Bucket::Month => {
                // Day 1 plus 32 days always lands in the following month.
                self.floor(bucket_start + Duration::days(32), offset)
            }
        }
    }

    /// Key of the bucket containing `t`; identical to what [`Bucket::sql_key`] yields.
    pub fn key(self, t: DateTime<Utc>, offset: UtcOffset) -> String {
        let local = offset.local(self.floor(t, offset));
        let fmt = match self {
            Bucket::Hour => "%Y-%m-%dT%H",
            Bucket::Day | Bucket::Week => "%Y-%m-%d",
            Bucket::Month => "%Y-%m",
        };
        local.format(fmt).to_string()
    }

    /// SQL expression computing the bucket key of timestamp column `u.at`-style
    /// text. Contains exactly one `?` placeholder, for
    /// [`UtcOffset::sqlite_modifier`]. The variants are compile-time constants.
    pub(crate) fn sql_key(self, column: TsColumn) -> &'static str {
        match (self, column) {
            (Bucket::Hour, TsColumn::UsageAt) => "strftime('%Y-%m-%dT%H', u.at, ?)",
            (Bucket::Day, TsColumn::UsageAt) => "strftime('%Y-%m-%d', u.at, ?)",
            (Bucket::Week, TsColumn::UsageAt) => {
                "strftime('%Y-%m-%d', u.at, ?, 'weekday 0', '-6 days')"
            }
            (Bucket::Month, TsColumn::UsageAt) => "strftime('%Y-%m', u.at, ?)",
            (Bucket::Hour, TsColumn::EventAt) => "strftime('%Y-%m-%dT%H', ev.at, ?)",
            (Bucket::Day, TsColumn::EventAt) => "strftime('%Y-%m-%d', ev.at, ?)",
            (Bucket::Week, TsColumn::EventAt) => {
                "strftime('%Y-%m-%d', ev.at, ?, 'weekday 0', '-6 days')"
            }
            (Bucket::Month, TsColumn::EventAt) => "strftime('%Y-%m', ev.at, ?)",
        }
    }

    /// Every bucket overlapping the range, in order, empty ones included.
    ///
    /// For an open-started range the series begins at the bucket containing
    /// `first_data` (and is empty when there is no data at all).
    pub fn series(
        self,
        range: &TimeRange,
        first_data: Option<DateTime<Utc>>,
    ) -> AnalyticsResult<Vec<BucketSpan>> {
        let from = if range.open_start {
            match first_data {
                Some(t) => t.max(range.start),
                None => return Ok(Vec::new()),
            }
        } else {
            range.start
        };
        let mut out = Vec::new();
        let mut start = self.floor(from, range.offset);
        while start < range.end {
            if out.len() >= MAX_BUCKETS {
                return Err(AnalyticsError::invalid(format!(
                    "the range needs more than {MAX_BUCKETS} {self:?} buckets; choose a coarser granularity"
                )));
            }
            let end = self.next(start, range.offset);
            out.push(BucketSpan {
                key: self.key(start, range.offset),
                start,
                end,
            });
            start = end;
        }
        Ok(out)
    }

    /// A granularity that keeps a series over `range` readable.
    pub fn suggested(range: &TimeRange) -> Bucket {
        let days = range.seconds() / 86_400.0;
        if range.open_start || days > 180.0 {
            Bucket::Month
        } else if days > 45.0 {
            Bucket::Week
        } else if days > 2.0 {
            Bucket::Day
        } else {
            Bucket::Hour
        }
    }
}

/// The timestamp columns that can be bucketed in SQL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TsColumn {
    UsageAt,
    EventAt,
}

#[cfg(test)]
mod tests;
