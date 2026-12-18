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
