use crate::error::{DigestError, DigestResult};
use chrono::{DateTime, Days, FixedOffset, NaiveDate, TimeZone, Utc};

/// Largest offset accepted, in minutes (UTC-18:00 to UTC+18:00, as RFC 3339).
const MAX_OFFSET_MINUTES: i32 = 18 * 60;

/// The local calendar day `date` at `utc_offset_minutes` east of UTC, as a
/// half-open UTC range `[start, end)`. A fixed offset: the caller passes the
/// offset in force on that day, so a daylight-saving change is the caller's
/// to resolve.
pub fn day_window(
    date: NaiveDate,
    utc_offset_minutes: i32,
) -> DigestResult<(DateTime<Utc>, DateTime<Utc>)> {
    if utc_offset_minutes.abs() > MAX_OFFSET_MINUTES {
        return Err(DigestError::Invalid(format!(
            "UTC offset of {utc_offset_minutes} minutes is outside +-18 hours"
        )));
    }
    let offset = FixedOffset::east_opt(utc_offset_minutes * 60)
        .ok_or_else(|| DigestError::Invalid(format!("UTC offset {utc_offset_minutes}")))?;
    let next = date
        .checked_add_days(Days::new(1))
        .ok_or_else(|| DigestError::Invalid(format!("no day after {date}")))?;
    let local = |d: NaiveDate| {
        offset
            .from_local_datetime(&d.and_time(chrono::NaiveTime::MIN))
            .single()
            .map(|t| t.with_timezone(&Utc))
            .ok_or_else(|| DigestError::Invalid(format!("{d} has no midnight at that offset")))
    };
    Ok((local(date)?, local(next)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    #[test]
    fn utc_day_is_midnight_to_midnight() {
        let (s, e) = day_window(day(2026, 12, 18), 0).unwrap();
        assert_eq!(s.to_rfc3339(), "2026-12-18T00:00:00+00:00");
        assert_eq!(e.to_rfc3339(), "2026-12-19T00:00:00+00:00");
    }

    #[test]
    fn east_and_west_offsets_shift_the_window() {
        let (s, _) = day_window(day(2026, 12, 18), 60).unwrap();
        assert_eq!(s.to_rfc3339(), "2026-12-17T23:00:00+00:00");
        let (s, e) = day_window(day(2026, 12, 18), -300).unwrap();
        assert_eq!(s.to_rfc3339(), "2026-12-18T05:00:00+00:00");
        assert_eq!(e.to_rfc3339(), "2026-12-19T05:00:00+00:00");
    }

    #[test]
    fn offsets_beyond_eighteen_hours_are_refused() {
        assert!(matches!(
            day_window(day(2026, 12, 18), 18 * 60 + 1),
            Err(DigestError::Invalid(_))
        ));
        assert!(day_window(day(2026, 12, 18), -18 * 60).is_ok());
    }
}
