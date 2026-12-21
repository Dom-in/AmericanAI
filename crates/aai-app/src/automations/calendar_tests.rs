use super::*;
use aai_automation::{Schedule, ScheduleSpec};

fn utc(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}

fn iso(times: &[DateTime<Utc>]) -> Vec<String> {
    times
        .iter()
        .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        .collect()
}

#[test]
fn a_week_of_weekday_mornings_expands_from_the_engine_schedule() {
    // Monday 14 to Monday 21 December 2026; Warsaw is UTC+1 in winter.
    let s = Schedule::new(ScheduleSpec::Weekdays {
        time: "09:00".into(),
    })
    .in_timezone("Europe/Warsaw")
    .compile()
    .unwrap();
    let (times, truncated) = expand(&s, utc("2026-12-14T00:00:00Z"), utc("2026-12-21T00:00:00Z"));
    assert!(!truncated);
    assert_eq!(
        iso(&times),
        [
            "2026-12-14T08:00:00Z",
            "2026-12-15T08:00:00Z",
            "2026-12-16T08:00:00Z",
            "2026-12-17T08:00:00Z",
            "2026-12-18T08:00:00Z",
        ]
    );
}

#[test]
fn a_month_keeps_local_time_across_the_daylight_saving_change() {
    // New York moves to summer time on 8 March 2026.
    let s = Schedule::daily_at("07:30")
        .in_timezone("America/New_York")
        .compile()
        .unwrap();
    let (times, _) = expand(&s, utc("2026-03-01T00:00:00Z"), utc("2026-03-31T23:59:59Z"));
    assert_eq!(times.len(), 31);
    assert_eq!(iso(&times[..1]), ["2026-03-01T12:30:00Z"]);
    assert_eq!(iso(&times[30..]), ["2026-03-31T11:30:00Z"]);
}

#[test]
fn a_very_frequent_schedule_is_capped_and_says_so() {
    let s = Schedule::new(ScheduleSpec::EveryMinutes { minutes: 1 })
        .compile()
        .unwrap();
    let (times, truncated) = expand(&s, utc("2026-12-01T00:00:00Z"), utc("2026-12-31T00:00:00Z"));
    assert!(truncated);
    assert_eq!(times.len(), OCCURRENCES_PER_SCHEDULE);
}

#[test]
fn a_range_without_fire_times_is_empty() {
    let s = Schedule::new(ScheduleSpec::Weekly {
        days: vec![aai_automation::Weekday::Sun],
        time: "10:00".into(),
    })
    .compile()
    .unwrap();
    // Monday to Friday.
    let (times, truncated) = expand(&s, utc("2026-12-14T00:00:00Z"), utc("2026-12-18T23:00:00Z"));
    assert!(times.is_empty() && !truncated);
}

#[test]
fn wake_timer_times_start_one_interval_after_the_last_wake() {
    let now = utc("2026-12-20T10:00:00Z");
    let (times, _) = wake_times(
        Some(utc("2026-12-20T09:40:00Z")),
        60,
        now,
        now,
        utc("2026-12-20T13:00:00Z"),
    );
    assert_eq!(
        iso(&times),
        [
            "2026-12-20T10:40:00Z",
            "2026-12-20T11:40:00Z",
            "2026-12-20T12:40:00Z"
        ]
    );
}

#[test]
fn a_wake_timer_that_has_not_fired_is_due_now_and_skips_to_the_range() {
    let now = utc("2026-12-20T10:00:00Z");
    let (times, _) = wake_times(None, 30, now, now, utc("2026-12-20T11:00:00Z"));
    assert_eq!(
        iso(&times),
        [
            "2026-12-20T10:00:00Z",
            "2026-12-20T10:30:00Z",
            "2026-12-20T11:00:00Z"
        ]
    );
    // A range starting later begins at the first time after its start.
    let (later, _) = wake_times(
        None,
        30,
        now,
        utc("2026-12-21T00:10:00Z"),
        utc("2026-12-21T01:00:00Z"),
    );
    assert_eq!(
        iso(&later),
        ["2026-12-21T00:30:00Z", "2026-12-21T01:00:00Z"]
    );
}

#[test]
fn a_run_at_the_first_moment_of_the_range_is_listed() {
    // Every day at midnight UTC; the day view of tomorrow asks for
    // [tomorrow 00:00, the day after 00:00).
    let s = Schedule::daily_at("00:00").compile().unwrap();
    let now = utc("2026-12-20T10:00:00Z");
    let (times, _) = upcoming(
        &s,
        now,
        utc("2026-12-21T00:00:00Z"),
        utc("2026-12-22T00:00:00Z"),
    );
    assert_eq!(iso(&times)[0], "2026-12-21T00:00:00Z");
    // Before now nothing is listed, also when the range began earlier.
    let (today, _) = upcoming(
        &s,
        now,
        utc("2026-12-20T00:00:00Z"),
        utc("2026-12-21T00:00:00Z"),
    );
    assert_eq!(iso(&today), ["2026-12-21T00:00:00Z"]);
}
