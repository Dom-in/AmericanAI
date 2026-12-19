use super::*;

fn utc(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}

#[test]
fn builtin_definitions_are_valid() {
    let company = CompanyId::new();
    for b in BuiltinReport::ALL {
        let d = b
            .definition(company, Some(ProjectId::new()), UtcOffset::UTC)
            .unwrap();
        d.validate().unwrap();
        assert_eq!(d.name, b.name());
    }
    assert!(
        BuiltinReport::ProjectStatus
            .definition(company, None, UtcOffset::UTC)
            .is_err()
    );
}

#[test]
fn sections_that_need_a_scope_reject_definitions_without_it() {
    let d = ReportDefinition {
        name: "x".into(),
        sections: vec![SectionKind::Projects],
        filter: Filter::default(),
        range: RangePreset::Today.into(),
        bucket: None,
        utc_offset: UtcOffset::UTC,
    };
    assert!(d.validate().is_err());
    let d = ReportDefinition {
        sections: vec![],
        ..d
    };
    assert!(d.validate().is_err());
}

#[test]
fn definitions_roundtrip_through_json() {
    let d = BuiltinReport::WeeklyCompany
        .definition(
            CompanyId::new(),
            None,
            UtcOffset::from_minutes(120).unwrap(),
        )
        .unwrap();
    let back: ReportDefinition = serde_json::from_str(&serde_json::to_string(&d).unwrap()).unwrap();
    assert_eq!(back, d);
}

#[test]
fn cadence_next_run_times() {
    let o = UtcOffset::from_minutes(120).unwrap();
    // Tuesday 2026-03-10 09:00 UTC = 11:00 local.
    let now = utc("2026-03-10T09:00:00Z");
    let daily = Cadence::Day {
        minute_of_day: 8 * 60,
        utc_offset: o,
    };
    assert_eq!(daily.next_after(now), utc("2026-03-11T06:00:00Z"));
    let daily_later = Cadence::Day {
        minute_of_day: 12 * 60,
        utc_offset: o,
    };
    assert_eq!(daily_later.next_after(now), utc("2026-03-10T10:00:00Z"));
    let weekly = Cadence::Week {
        weekday: 0,
        minute_of_day: 8 * 60,
        utc_offset: o,
    };
    assert_eq!(weekly.next_after(now), utc("2026-03-16T06:00:00Z"));
    let monthly = Cadence::Month {
        day: 1,
        minute_of_day: 0,
        utc_offset: o,
    };
    assert_eq!(monthly.next_after(now), utc("2026-03-31T22:00:00Z"));
    // Exactly at a due time: the next one, not the same one.
    assert_eq!(
        daily.next_after(utc("2026-03-11T06:00:00Z")),
        utc("2026-03-12T06:00:00Z")
    );
}

#[test]
fn cadence_validation() {
    let o = UtcOffset::UTC;
    assert!(
        Cadence::Day {
            minute_of_day: 1440,
            utc_offset: o
        }
        .validate()
        .is_err()
    );
    assert!(
        Cadence::Week {
            weekday: 7,
            minute_of_day: 0,
            utc_offset: o
        }
        .validate()
        .is_err()
    );
    assert!(
        Cadence::Month {
            day: 29,
            minute_of_day: 0,
            utc_offset: o
        }
        .validate()
        .is_err()
    );
    assert!(
        Cadence::Month {
            day: 28,
            minute_of_day: 1439,
            utc_offset: o
        }
        .validate()
        .is_ok()
    );
}
