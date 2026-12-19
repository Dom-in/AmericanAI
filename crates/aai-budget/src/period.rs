//! Budget periods: the calendar day or month containing "now", in the owner's
//! UTC offset.
//!
//! The offset is fixed for one computation. Across a daylight-saving change a
//! period boundary can be off by the shift (one hour); the caller passes the
//! owner's current offset.

use crate::error::{BudgetError, BudgetResult};
use chrono::{DateTime, Datelike, FixedOffset, NaiveDate, TimeZone, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Period {
    Daily,
    Monthly,
}

impl Period {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Daily => "daily",
            Self::Monthly => "monthly",
        }
    }
    pub(crate) fn parse(s: &str) -> BudgetResult<Self> {
        match s {
            "daily" => Ok(Self::Daily),
            "monthly" => Ok(Self::Monthly),
            o => Err(BudgetError::Corrupt(format!("unknown period {o:?}"))),
        }
    }

    /// The span of this period that contains `now`.
    pub fn span(self, now: DateTime<Utc>, offset: FixedOffset) -> BudgetResult<Span> {
        let local = now.with_timezone(&offset).date_naive();
        let (first, next) = match self {
            Self::Daily => (local, local.succ_opt()),
            Self::Monthly => {
                let first = NaiveDate::from_ymd_opt(local.year(), local.month(), 1);
                let next = if local.month() == 12 {
                    NaiveDate::from_ymd_opt(local.year() + 1, 1, 1)
                } else {
                    NaiveDate::from_ymd_opt(local.year(), local.month() + 1, 1)
                };
                (first.ok_or_else(|| out_of_range(now))?, next)
            }
        };
        let next = next.ok_or_else(|| out_of_range(now))?;
        Ok(Span {
            start: midnight(first, offset)?,
            end: midnight(next, offset)?,
        })
    }
}

fn out_of_range(now: DateTime<Utc>) -> BudgetError {
    BudgetError::Invalid(format!("{now} is outside the supported calendar"))
}

fn midnight(d: NaiveDate, offset: FixedOffset) -> BudgetResult<DateTime<Utc>> {
    let naive = d
        .and_hms_opt(0, 0, 0)
        .ok_or_else(|| BudgetError::Invalid(format!("no midnight on {d}")))?;
    offset
        .from_local_datetime(&naive)
        .single()
        .map(|t| t.with_timezone(&Utc))
        .ok_or_else(|| BudgetError::Invalid(format!("midnight on {d} is ambiguous")))
}

/// A half-open UTC interval `[start, end)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn monthly_span_in_utc() {
        let s = Period::Monthly
            .span(
                at("2026-03-15T10:00:00Z"),
                FixedOffset::east_opt(0).unwrap(),
            )
            .unwrap();
        assert_eq!(s.start, at("2026-03-01T00:00:00Z"));
        assert_eq!(s.end, at("2026-04-01T00:00:00Z"));
    }

    #[test]
    fn december_rolls_into_next_year() {
        let s = Period::Monthly
            .span(
                at("2026-12-31T23:59:59Z"),
                FixedOffset::east_opt(0).unwrap(),
            )
            .unwrap();
        assert_eq!(s.end, at("2027-01-01T00:00:00Z"));
    }

    #[test]
    fn daily_span_follows_the_owner_offset() {
        // 23:30 UTC on the 1st is already the 2nd at UTC+2.
        let plus2 = FixedOffset::east_opt(2 * 3600).unwrap();
        let s = Period::Daily
            .span(at("2026-03-01T23:30:00Z"), plus2)
            .unwrap();
        assert_eq!(s.start, at("2026-03-01T22:00:00Z"));
        assert_eq!(s.end, at("2026-03-02T22:00:00Z"));
        // The month starts at local midnight too.
        let m = Period::Monthly
            .span(at("2026-02-28T23:30:00Z"), plus2)
            .unwrap();
        assert_eq!(m.start, at("2026-02-28T22:00:00Z"));
    }

    #[test]
    fn names_round_trip_and_unknown_names_are_corrupt() {
        for p in [Period::Daily, Period::Monthly] {
            assert_eq!(Period::parse(p.as_str()).unwrap(), p);
        }
        assert!(matches!(
            Period::parse("weekly"),
            Err(BudgetError::Corrupt(_))
        ));
    }
}
