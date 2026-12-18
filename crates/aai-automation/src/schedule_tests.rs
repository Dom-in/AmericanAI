use super::*;

fn utc(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}

fn next(s: &Schedule, after: &str) -> String {
    s.compile()
        .unwrap()
        .next_after(utc(after))
        .unwrap()
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

#[test]
fn presets_in_utc() {
    assert_eq!(
        next(&Schedule::daily_at("09:00"), "2026-12-17T08:00:00Z"),
        "2026-12-17T09:00:00Z"
    );
    assert_eq!(
        next(&Schedule::daily_at("9:05"), "2026-12-17T09:05:00Z"),
        "2026-12-18T09:05:00Z"
    );
    // Thursday 17th -> Friday 18th -> Monday 21st.
    let weekdays = Schedule::new(ScheduleSpec::Weekdays {
        time: "18:30".into(),
    });
    assert_eq!(
        next(&weekdays, "2026-12-18T18:30:00Z"),
        "2026-12-21T18:30:00Z"
    );
    let weekly = Schedule::new(ScheduleSpec::Weekly {
        days: vec![Weekday::Sun, Weekday::Wed],
        time: "07:00".into(),
    });
    assert_eq!(
        next(&weekly, "2026-12-17T00:00:00Z"),
        "2026-12-20T07:00:00Z"
    );
    assert_eq!(
        next(&weekly, "2026-12-20T07:00:00Z"),
        "2026-12-23T07:00:00Z"
    );
}

#[test]
fn intervals_are_epoch_anchored_and_strictly_after() {
    let s = Schedule::new(ScheduleSpec::EveryMinutes { minutes: 45 });
    // 45-minute slots do not align to the hour; they align to the epoch.
    let first = s
        .compile()
        .unwrap()
        .next_after(utc("2026-12-17T10:00:00Z"))
        .unwrap();
    assert_eq!(first.timestamp() % (45 * 60), 0);
    assert!(first > utc("2026-12-17T10:00:00Z") && first <= utc("2026-12-17T10:45:00Z"));
    assert_eq!(
        s.compile().unwrap().next_after(first).unwrap(),
        first + Duration::minutes(45)
    );
    let h = Schedule::new(ScheduleSpec::EveryHours { hours: 2 });
    assert_eq!(next(&h, "2026-12-17T10:00:00Z"), "2026-12-17T12:00:00Z");
    assert_eq!(next(&h, "2026-12-17T10:00:01Z"), "2026-12-17T12:00:00Z");
}

#[test]
fn local_time_is_kept_across_seasons() {
    let s = Schedule::daily_at("09:00").in_timezone("Europe/Warsaw");
    // Winter: CET = UTC+1.
    assert_eq!(next(&s, "2026-12-17T00:00:00Z"), "2026-12-17T08:00:00Z");
    // Summer: CEST = UTC+2.
    assert_eq!(next(&s, "2026-07-01T00:00:00Z"), "2026-07-01T07:00:00Z");
    // Across the change itself (29 March 2026): 09:00 local both days.
    assert_eq!(next(&s, "2026-03-28T08:00:00Z"), "2026-03-29T07:00:00Z");
}

#[test]
fn spring_forward_fires_once_at_the_end_of_the_gap() {
    // Warsaw, 29 March 2026: 02:00 -> 03:00 local (01:00 UTC).
    let s = Schedule::daily_at("02:30").in_timezone("Europe/Warsaw");
    let c = s.compile().unwrap();
    let day_before = c.next_after(utc("2026-03-27T12:00:00Z")).unwrap();
    assert_eq!(day_before, utc("2026-03-28T01:30:00Z"));
    let gap_day = c.next_after(day_before).unwrap();
    assert_eq!(
        gap_day,
        utc("2026-03-29T01:00:00Z"),
        "02:30 does not exist; fire when the gap ends (03:00 local)"
    );
    let day_after = c.next_after(gap_day).unwrap();
    assert_eq!(day_after, utc("2026-03-30T00:30:00Z"));
}

#[test]
fn several_gap_candidates_collapse_into_one_fire() {
    // 02:00, 02:15, 02:30 and 02:45 all fall in the gap: one fire, not four.
    let c = Schedule::cron("*/15 2 * * *")
        .in_timezone("Europe/Warsaw")
        .compile()
        .unwrap();
    let fires = c.between(
        utc("2026-03-29T00:00:00Z"),
        utc("2026-03-29T23:00:00Z"),
        100,
    );
    assert_eq!(fires, vec![utc("2026-03-29T01:00:00Z")]);
}

#[test]
fn wildcard_hour_jobs_skip_the_gap_and_keep_their_rhythm() {
    let c = Schedule::cron("30 * * * *")
        .in_timezone("Europe/Warsaw")
        .compile()
        .unwrap();
    let fires = c.between(
        utc("2026-03-29T00:00:00Z"),
        utc("2026-03-29T03:00:00Z"),
        100,
    );
    // 01:30 local (00:30Z), [02:30 local does not exist], 03:30 local (01:30Z), 04:30 local (02:30Z).
    assert_eq!(
        fires,
        vec![
            utc("2026-03-29T00:30:00Z"),
            utc("2026-03-29T01:30:00Z"),
            utc("2026-03-29T02:30:00Z")
        ]
    );
}

#[test]
fn fall_back_fires_a_pinned_job_once() {
    // Warsaw, 25 October 2026: 03:00 -> 02:00 local; 02:30 happens at 00:30Z and 01:30Z.
    let c = Schedule::daily_at("02:30")
        .in_timezone("Europe/Warsaw")
        .compile()
        .unwrap();
    let fires = c.between(
        utc("2026-10-24T12:00:00Z"),
        utc("2026-10-26T12:00:00Z"),
        100,
    );
    assert_eq!(
        fires,
        vec![utc("2026-10-25T00:30:00Z"), utc("2026-10-26T01:30:00Z")]
    );
    // Asking again from inside the repeated hour must not produce the second occurrence.
    assert_eq!(
        c.next_after(utc("2026-10-25T00:45:00Z")).unwrap(),
        utc("2026-10-26T01:30:00Z")
    );
}

#[test]
fn fall_back_keeps_frequent_jobs_running_through_both_passes() {
    let c = Schedule::cron("*/30 * * * *")
        .in_timezone("Europe/Warsaw")
        .compile()
        .unwrap();
    let fires = c.between(
        utc("2026-10-24T23:59:00Z"),
        utc("2026-10-25T02:00:00Z"),
        100,
    );
    let expected: Vec<_> = ["00:00", "00:30", "01:00", "01:30", "02:00"]
        .iter()
        .map(|t| utc(&format!("2026-10-25T{t}:00Z")))
        .collect();
    assert_eq!(
        fires, expected,
        "every 30 real minutes, no hole and no duplicates"
    );
}

#[test]
fn fire_times_are_strictly_increasing_across_a_whole_year() {
    for (expr, zone) in [
        ("*/20 * * * *", "America/New_York"),
        ("15 2 * * *", "America/New_York"),
        ("0 1 * * *", "Australia/Lord_Howe"),
    ] {
        let c = Schedule::cron(expr).in_timezone(zone).compile().unwrap();
        let mut t = utc("2026-01-01T00:00:00Z");
        let end = utc("2027-01-01T00:00:00Z");
        let mut n = 0;
        while let Some(next) = c.next_after(t) {
            assert!(next > t, "{expr} in {zone}: {next} is not after {t}");
            if next > end {
                break;
            }
            t = next;
            n += 1;
        }
        assert!(n >= 365, "{expr} in {zone} fired only {n} times");
    }
}

#[test]
fn pinned_daily_job_fires_exactly_once_per_local_day_all_year() {
    let c = Schedule::daily_at("02:30")
        .in_timezone("America/New_York")
        .compile()
        .unwrap();
    let fires = c.between(
        utc("2026-01-01T00:00:00Z"),
        utc("2027-01-01T00:00:00Z"),
        1000,
    );
    assert_eq!(fires.len(), 365);
    let days: std::collections::BTreeSet<_> = fires
        .iter()
        .map(|t| t.with_timezone(&chrono_tz::America::New_York).date_naive())
        .collect();
    assert_eq!(days.len(), 365, "one fire per local calendar day");
}

#[test]
fn invalid_schedules_are_rejected() {
    let bad = [
        Schedule::cron("nonsense"),
        Schedule::cron("0 0 30 2 *"),
        Schedule::daily_at("25:00"),
        Schedule::daily_at("9"),
        Schedule::daily_at("09:5"),
        Schedule::daily_at("ab:cd"),
        Schedule::daily_at("09:00").in_timezone("Mars/Olympus"),
        Schedule::new(ScheduleSpec::EveryMinutes { minutes: 0 }),
        Schedule::new(ScheduleSpec::EveryHours { hours: 1000 }),
        Schedule::new(ScheduleSpec::Weekly {
            days: vec![],
            time: "09:00".into(),
        }),
    ];
    for s in bad {
        assert!(s.compile().is_err(), "{s:?} should be rejected");
    }
}

#[test]
fn json_shape() {
    let s = Schedule::daily_at("09:00")
        .in_timezone("Europe/Warsaw")
        .on_missed(MissedRunPolicy::Skip);
    let j = serde_json::to_value(&s).unwrap();
    assert_eq!(
        j,
        serde_json::json!({"kind": "daily_at", "time": "09:00", "timezone": "Europe/Warsaw", "missed": "skip"})
    );
    assert_eq!(serde_json::from_value::<Schedule>(j).unwrap(), s);
    let minimal: Schedule =
        serde_json::from_value(serde_json::json!({"kind": "cron", "expression": "0 9 * * 1-5"}))
            .unwrap();
    assert_eq!(minimal.timezone, "UTC");
    assert_eq!(minimal.missed, MissedRunPolicy::RunOnce);
}
