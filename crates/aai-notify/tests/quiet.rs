//! Quiet hours: crossing midnight, daylight saving, and critical bypass.

use aai_notify::*;
use chrono::{DateTime, FixedOffset, NaiveTime, TimeZone};

fn t(h: u32, m: u32) -> NaiveTime {
    NaiveTime::from_hms_opt(h, m, 0).unwrap()
}

/// A wall-clock reading in a zone with the given UTC offset (hours).
fn at(offset_h: i32, y: i32, mo: u32, d: u32, h: u32, mi: u32) -> Moment {
    let tz = FixedOffset::east_opt(offset_h * 3600).unwrap();
    let dt: DateTime<FixedOffset> = tz.with_ymd_and_hms(y, mo, d, h, mi, 0).unwrap();
    Moment::from_zoned(&dt)
}

fn night() -> NotifyPrefs {
    NotifyPrefs {
        quiet_hours: Some(QuietHours {
            start: t(22, 0),
            end: t(7, 0),
        }),
        focus: FocusMode::Off,
        ..Default::default()
    }
}

fn approval(id: &str) -> Candidate {
    Candidate::new(NotifyKind::ToolApproval, id, "Run cargo publish")
}

#[test]
fn window_crossing_midnight() {
    let q = night().quiet_hours.unwrap();
    assert!(q.contains(t(22, 0)));
    assert!(q.contains(t(23, 59)));
    assert!(q.contains(t(0, 0)));
    assert!(q.contains(t(6, 59)));
    assert!(!q.contains(t(7, 0)));
    assert!(!q.contains(t(21, 59)));
    assert!(!q.contains(t(12, 0)));
}

#[test]
fn same_day_window() {
    let q = QuietHours {
        start: t(12, 0),
        end: t(13, 0),
    };
    assert!(q.contains(t(12, 30)));
    assert!(!q.contains(t(13, 0)));
    assert!(!q.contains(t(23, 0)));
}

#[test]
fn held_overnight_then_released_coalesced_in_the_morning() {
    let mut p = NotifyPolicy::new(night()).unwrap();
    let bg = FocusState::background();
    for (i, h) in [(1, 23), (2, 1), (3, 5)] {
        let d = if h >= 22 { 10 } else { 11 };
        let r = p.offer(approval(&format!("a{i}")), at(0, 2026, 3, d, h, 0), &bg);
        assert_eq!(r, Decision::Held(HoldReason::QuietHours));
    }
    assert!(p.flush(at(0, 2026, 3, 11, 6, 59), &bg).is_empty());
    let out = p.flush(at(0, 2026, 3, 11, 7, 0), &bg);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].title, "3 approvals waiting");
    assert_eq!(out[0].count, 3);
    assert_eq!(p.held_count(NotifyKind::ToolApproval), 0);
}

#[test]
fn spring_forward_keeps_the_wall_clock_window() {
    // US: 2026-03-08 02:00 EST (-5) jumps to 03:00 EDT (-4).
    let mut p = NotifyPolicy::new(night()).unwrap();
    let bg = FocusState::background();
    let before = at(-5, 2026, 3, 8, 1, 59);
    let after = at(-4, 2026, 3, 8, 3, 0);
    assert_eq!((after.utc - before.utc).num_minutes(), 1);
    assert!(p.prefs().is_quiet(before.local) && p.prefs().is_quiet(after.local));
    assert!(matches!(
        p.offer(approval("x"), after, &bg),
        Decision::Held(HoldReason::QuietHours)
    ));
    // Release follows the wall clock (07:00 EDT), not elapsed real time.
    assert!(p.flush(at(-4, 2026, 3, 8, 6, 59), &bg).is_empty());
    assert_eq!(p.flush(at(-4, 2026, 3, 8, 7, 0), &bg).len(), 1);
}

#[test]
fn fall_back_repeated_hour_stays_quiet_and_rate_counts_real_time() {
    // US: 2026-11-01 02:00 EDT (-4) falls back to 01:00 EST (-5); 01:30 happens twice.
    let mut p = NotifyPolicy::new(night()).unwrap();
    let bg = FocusState::background();
    let first = at(-4, 2026, 11, 1, 1, 30);
    let second = at(-5, 2026, 11, 1, 1, 30);
    assert_eq!(first.local, second.local);
    assert_eq!((second.utc - first.utc).num_minutes(), 60);
    assert!(p.prefs().is_quiet(first.local) && p.prefs().is_quiet(second.local));
    p.offer(approval("a"), first, &bg);
    p.offer(approval("b"), second, &bg);
    assert_eq!(p.held_count(NotifyKind::ToolApproval), 2);
    let out = p.flush(at(-5, 2026, 11, 1, 7, 0), &bg);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].count, 2);
}

#[test]
fn critical_respects_quiet_hours_unless_enabled() {
    let bg = FocusState::background();
    let night_time = at(0, 2026, 3, 10, 23, 0);
    let stop = || Candidate::new(NotifyKind::EmergencyStop, "estop", "Emergency stop");

    let mut p = NotifyPolicy::new(night()).unwrap();
    assert_eq!(
        p.offer(stop(), night_time, &bg),
        Decision::Held(HoldReason::QuietHours)
    );
    assert!(p.flush(night_time, &bg).is_empty());

    let mut prefs = night();
    prefs.critical_bypasses_quiet_hours = true;
    let mut p = NotifyPolicy::new(prefs).unwrap();
    match p.offer(stop(), night_time, &bg) {
        Decision::Show(toast) => {
            assert!(toast.critical);
            assert_eq!(toast.title, "Emergency stop triggered");
        }
        other => panic!("expected a toast, got {other:?}"),
    }
    // Non-critical items are still held.
    assert_eq!(
        p.offer(approval("a"), night_time, &bg),
        Decision::Held(HoldReason::QuietHours)
    );
}

#[test]
fn critical_held_overnight_is_released_alone_not_in_a_summary() {
    let mut p = NotifyPolicy::new(night()).unwrap();
    let bg = FocusState::background();
    let n = at(0, 2026, 3, 10, 23, 0);
    p.offer(approval("a"), n, &bg);
    p.offer(Candidate::new(NotifyKind::RunFailed, "r1", "Build"), n, &bg);
    p.offer(
        Candidate::new(NotifyKind::AllAccountsAuthFailed, "all", ""),
        n,
        &bg,
    );
    let out = p.flush(at(0, 2026, 3, 11, 7, 0), &bg);
    assert_eq!(out.len(), 2);
    assert!(out[0].critical && out[0].kind == Some(NotifyKind::AllAccountsAuthFailed));
    assert_eq!(out[1].kind, None);
    assert_eq!(out[1].title, "2 items need you");
    assert_eq!(out[1].body, "1 approval waiting, 1 run failed");
    assert_eq!(out[1].link, DeepLink::screen(Screen::Home));
}

#[test]
fn approvals_held_overnight_unless_the_owner_lets_them_through() {
    let bg = FocusState::background();
    // 23:30 and 02:00 are inside a 22:00 to 07:00 window, on either side of midnight.
    let late = at(0, 2026, 3, 10, 23, 30);
    let small_hours = at(0, 2026, 3, 11, 2, 0);
    let failed = || Candidate::new(NotifyKind::RunFailed, "r1", "Build");

    // Default: approvals wait for the morning like everything else.
    let mut p = NotifyPolicy::new(night()).unwrap();
    assert!(!p.prefs().approvals_bypass_quiet_hours);
    assert_eq!(
        p.offer(approval("a"), late, &bg),
        Decision::Held(HoldReason::QuietHours)
    );

    let mut prefs = night();
    prefs.approvals_bypass_quiet_hours = true;
    let mut p = NotifyPolicy::new(prefs).unwrap();
    for (now, id) in [(late, "a"), (small_hours, "b")] {
        assert!(
            matches!(p.offer(approval(id), now, &bg), Decision::Show(_)),
            "{id}"
        );
    }
    for kind in [NotifyKind::AutomationApproval, NotifyKind::PlanDecision] {
        assert!(matches!(
            p.offer(Candidate::new(kind, "x", "Deploy"), small_hours, &bg),
            Decision::Show(_)
        ));
    }
    // Everything else still waits, critical items included (their own switch is off).
    assert_eq!(
        p.offer(failed(), small_hours, &bg),
        Decision::Held(HoldReason::QuietHours)
    );
    let question = Candidate::new(NotifyKind::Question, "q", "Which branch?");
    assert_eq!(
        p.offer(question, small_hours, &bg),
        Decision::Held(HoldReason::QuietHours)
    );
    let stop = Candidate::new(NotifyKind::EmergencyStop, "estop", "Emergency stop");
    assert_eq!(
        p.offer(stop, small_hours, &bg),
        Decision::Held(HoldReason::QuietHours)
    );
    // Held items still wait for 07:00.
    assert!(p.flush(at(0, 2026, 3, 11, 6, 59), &bg).is_empty());
    assert!(!p.flush(at(0, 2026, 3, 11, 7, 0), &bg).is_empty());
}

#[test]
fn approval_held_while_coalescing_is_released_during_quiet_hours_when_allowed() {
    let bg = FocusState::background();
    let mut prefs = night();
    prefs.approvals_bypass_quiet_hours = true;
    let mut p = NotifyPolicy::new(prefs).unwrap();
    let first = at(0, 2026, 3, 10, 23, 50);
    assert!(matches!(
        p.offer(approval("a"), first, &bg),
        Decision::Show(_)
    ));
    // A second approval right after is coalesced, not held for the night.
    assert!(matches!(
        p.offer(approval("b"), at(0, 2026, 3, 10, 23, 51), &bg),
        Decision::Held(HoldReason::Coalescing { .. })
    ));
    // Released after the coalescing window, past midnight and still quiet.
    let out = p.flush(at(0, 2026, 3, 11, 0, 5), &bg);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].kind, Some(NotifyKind::ToolApproval));
}
