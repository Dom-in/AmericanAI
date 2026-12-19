use super::*;

fn utc(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}

fn off(m: i32) -> UtcOffset {
    UtcOffset::from_minutes(m).unwrap()
}

#[test]
fn offsets_are_validated_and_labelled() {
    assert!(UtcOffset::from_minutes(15 * 60).is_err());
    assert!(UtcOffset::from_minutes(-13 * 60).is_err());
    assert_eq!(off(330).label(), "+05:30");
    assert_eq!(off(-480).label(), "-08:00");
    assert_eq!(off(0).label(), "+00:00");
    assert_eq!(off(330).sqlite_modifier(), "+330 minutes");
    assert_eq!(off(-480).sqlite_modifier(), "-480 minutes");
}

#[test]
fn day_buckets_follow_the_offset_not_utc() {
    // 20:00 UTC on the 9th is already the 10th at +05:30.
    let t = utc("2026-03-09T20:00:00Z");
    assert_eq!(Bucket::Day.key(t, off(330)), "2026-03-10");
    assert_eq!(Bucket::Day.key(t, off(0)), "2026-03-09");
    // 03:00 UTC on the 9th is still the 8th at -08:00.
    let t = utc("2026-03-09T03:00:00Z");
    assert_eq!(Bucket::Day.key(t, off(-480)), "2026-03-08");
    assert_eq!(Bucket::Day.floor(t, off(-480)), utc("2026-03-08T08:00:00Z"));
}

#[test]
fn hour_buckets_with_half_hour_offset() {
    let t = utc("2026-03-09T20:10:00Z"); // 01:40 local at +05:30
    assert_eq!(Bucket::Hour.key(t, off(330)), "2026-03-10T01");
    assert_eq!(Bucket::Hour.floor(t, off(330)), utc("2026-03-09T19:30:00Z"));
    assert_eq!(
        Bucket::Hour.next(utc("2026-03-09T19:30:00Z"), off(330)),
        utc("2026-03-09T20:30:00Z")
    );
}

#[test]
fn weeks_start_on_monday() {
    // 2026-03-15 is a Sunday; its week began on Monday the 9th.
    assert_eq!(
        Bucket::Week.key(utc("2026-03-15T23:59:59Z"), off(0)),
        "2026-03-09"
    );
    assert_eq!(
        Bucket::Week.key(utc("2026-03-16T00:00:00Z"), off(0)),
        "2026-03-16"
    );
    // Sunday 22:00 UTC is already Monday at +05:30.
    assert_eq!(
        Bucket::Week.key(utc("2026-03-15T22:00:00Z"), off(330)),
        "2026-03-16"
    );
}

#[test]
fn month_buckets_cross_boundaries_and_years() {
    let o = off(-300);
    // 02:00 UTC on Jan 1st is still December at -05:00.
    assert_eq!(Bucket::Month.key(utc("2027-01-01T02:00:00Z"), o), "2026-12");
    let dec = Bucket::Month.floor(utc("2026-12-15T12:00:00Z"), o);
    assert_eq!(dec, utc("2026-12-01T05:00:00Z"));
    assert_eq!(Bucket::Month.next(dec, o), utc("2027-01-01T05:00:00Z"));
    // February in a non-leap and a leap year.
    let feb = Bucket::Month.floor(utc("2027-02-10T00:00:00Z"), off(0));
    assert_eq!(Bucket::Month.next(feb, off(0)), utc("2027-03-01T00:00:00Z"));
    let feb = Bucket::Month.floor(utc("2028-02-29T23:00:00Z"), off(0));
    assert_eq!(feb, utc("2028-02-01T00:00:00Z"));
    assert_eq!(Bucket::Month.next(feb, off(0)), utc("2028-03-01T00:00:00Z"));
}

#[test]
fn series_contains_empty_buckets_and_partial_edges() {
    let r = TimeRange::new(
        utc("2026-01-30T12:00:00Z"),
        utc("2026-02-02T01:00:00Z"),
        off(0),
    )
    .unwrap();
    let days = Bucket::Day.series(&r, None).unwrap();
    let keys: Vec<&str> = days.iter().map(|b| b.key.as_str()).collect();
    assert_eq!(
        keys,
        ["2026-01-30", "2026-01-31", "2026-02-01", "2026-02-02"]
    );
    assert_eq!(days[0].start, utc("2026-01-30T00:00:00Z"));
    assert_eq!(days[3].end, utc("2026-02-03T00:00:00Z"));
    let months = Bucket::Month.series(&r, None).unwrap();
    assert_eq!(
        months.iter().map(|b| b.key.as_str()).collect::<Vec<_>>(),
        ["2026-01", "2026-02"]
    );
}

#[test]
fn open_range_series_starts_at_first_data() {
    let now = utc("2026-03-10T10:00:00Z");
    let r = Range::from(RangePreset::AllTime)
        .resolve(now, off(0))
        .unwrap();
    assert!(Bucket::Day.series(&r, None).unwrap().is_empty());
    let s = Bucket::Day
        .series(&r, Some(utc("2026-03-08T23:00:00Z")))
        .unwrap();
    assert_eq!(s.len(), 3);
}

#[test]
fn too_many_buckets_is_an_error_not_a_hang() {
    let r = TimeRange::new(
        utc("2000-01-01T00:00:00Z"),
        utc("2026-01-01T00:00:00Z"),
        off(0),
    )
    .unwrap();
    assert!(Bucket::Hour.series(&r, None).is_err());
    assert!(Bucket::Month.series(&r, None).is_ok());
}

#[test]
fn presets_resolve_in_the_user_offset() {
    let now = utc("2026-03-09T20:00:00Z"); // Tuesday 2026-03-10 01:30 at +05:30
    let o = off(330);
    let today = Range::from(RangePreset::Today).resolve(now, o).unwrap();
    assert_eq!(today.start, utc("2026-03-09T18:30:00Z"));
    assert_eq!(today.end, utc("2026-03-10T18:30:00Z"));
    let month = Range::from(RangePreset::ThisMonth).resolve(now, o).unwrap();
    assert_eq!(month.start, utc("2026-02-28T18:30:00Z"));
    assert_eq!(month.end, utc("2026-03-31T18:30:00Z"));
    let last = Range::from(RangePreset::LastMonth).resolve(now, o).unwrap();
    assert_eq!(last.start, utc("2026-01-31T18:30:00Z"));
    assert_eq!(last.end, month.start);
    let week = Range::from(RangePreset::ThisWeek).resolve(now, o).unwrap();
    assert_eq!(week.start, utc("2026-03-08T18:30:00Z")); // Monday 00:00 local
    let seven = Range::from(RangePreset::Last7Days).resolve(now, o).unwrap();
    assert_eq!(Bucket::Day.series(&seven, None).unwrap().len(), 7);
}

#[test]
fn custom_range_must_be_ordered() {
    let t = utc("2026-03-09T20:00:00Z");
    assert!(
        Range::Custom { start: t, end: t }
            .resolve(t, off(0))
            .is_err()
    );
}

#[test]
fn overlap_is_clipped() {
    let r = TimeRange::new(
        utc("2026-03-09T00:00:00Z"),
        utc("2026-03-10T00:00:00Z"),
        off(0),
    )
    .unwrap();
    assert_eq!(
        r.overlap_seconds(utc("2026-03-08T23:00:00Z"), utc("2026-03-09T01:00:00Z")),
        3600.0
    );
    assert_eq!(
        r.overlap_seconds(utc("2026-03-11T00:00:00Z"), utc("2026-03-12T00:00:00Z")),
        0.0
    );
}
