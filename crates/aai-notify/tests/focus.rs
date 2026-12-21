//! Focus mode: routing, digest batching, quiet hours, and reminders that
//! never decide anything.

use aai_notify::*;
use chrono::{Duration, NaiveTime, TimeZone, Utc};

fn at_mins(m: i64) -> Moment {
    let base = Utc.with_ymd_and_hms(2026, 6, 1, 12, 0, 0).unwrap();
    Moment::from_zoned(&(base + Duration::minutes(m)))
}

fn c(kind: NotifyKind, id: &str) -> Candidate {
    Candidate::new(kind, id, format!("Item {id}"))
}

fn with(focus: FocusMode) -> NotifyPolicy {
    NotifyPolicy::new(NotifyPrefs {
        focus,
        ..Default::default()
    })
    .unwrap()
}

const BG: FocusState = FocusState {
    window_focused: false,
    open: None,
};

#[test]
fn routing_keeps_decisions_and_critical_items_immediate() {
    for kind in NotifyKind::ALL {
        assert_eq!(route(FocusMode::Off, kind), Route::Immediate, "{kind:?}");
    }
    for kind in [
        NotifyKind::ToolApproval,
        NotifyKind::Question,
        NotifyKind::PlanDecision,
        NotifyKind::InboxMessage,
        NotifyKind::BudgetIncident,
        NotifyKind::EmergencyStop,
        NotifyKind::AllAccountsAuthFailed,
    ] {
        assert_eq!(route(FocusMode::Digest, kind), Route::Immediate, "{kind:?}");
        assert_eq!(
            route(FocusMode::DecisionsOnly, kind),
            Route::Immediate,
            "{kind:?}"
        );
    }
    for kind in [
        NotifyKind::TaskCompleted,
        NotifyKind::Review,
        NotifyKind::RunFailed,
        NotifyKind::MilestoneReached,
        NotifyKind::AssistantProposal,
    ] {
        assert_eq!(route(FocusMode::Digest, kind), Route::Digest, "{kind:?}");
        assert_eq!(
            route(FocusMode::DecisionsOnly, kind),
            Route::Skip,
            "{kind:?}"
        );
    }
}

#[test]
fn decisions_only_toasts_approvals_and_drops_the_rest() {
    let mut p = with(FocusMode::DecisionsOnly);
    assert!(matches!(
        p.offer(c(NotifyKind::ToolApproval, "a1"), at_mins(0), &BG),
        Decision::Show(_)
    ));
    assert!(matches!(
        p.offer(c(NotifyKind::PlanDecision, "p1"), at_mins(0), &BG),
        Decision::Show(_)
    ));
    assert_eq!(
        p.offer(c(NotifyKind::RunFailed, "r1"), at_mins(0), &BG),
        Decision::Dropped(DropReason::FocusMode)
    );
    assert_eq!(
        p.offer(c(NotifyKind::TaskCompleted, "t1"), at_mins(0), &BG),
        Decision::Dropped(DropReason::FocusMode)
    );
    assert!(p.flush(at_mins(120), &BG).is_empty());
}

#[test]
fn digest_batches_into_one_toast_at_the_interval() {
    let mut p = with(FocusMode::Digest);
    let due = at_mins(30).utc;
    for (i, kind) in [
        NotifyKind::TaskCompleted,
        NotifyKind::TaskCompleted,
        NotifyKind::TaskCompleted,
        NotifyKind::RunFailed,
        NotifyKind::Review,
    ]
    .into_iter()
    .enumerate()
    {
        let d = p.offer(c(kind, &format!("x{i}")), at_mins(i as i64), &BG);
        assert_eq!(d, Decision::Held(HoldReason::Digest { until: due }));
    }
    // A decision is not batched.
    assert!(matches!(
        p.offer(c(NotifyKind::ToolApproval, "a1"), at_mins(5), &BG),
        Decision::Show(_)
    ));
    // The same item again is a duplicate, not a second line in the digest.
    assert_eq!(
        p.offer(c(NotifyKind::RunFailed, "x3"), at_mins(6), &BG),
        Decision::Dropped(DropReason::Duplicate)
    );
    let status = p.digest_status();
    assert_eq!(status.pending, 5);
    assert_eq!(status.due, Some(due));
    assert_eq!(p.next_due(), Some(due));

    assert!(p.flush(at_mins(29), &BG).is_empty());
    let out = p.flush(at_mins(30), &BG);
    assert_eq!(out.len(), 1);
    let t = &out[0];
    assert_eq!(t.purpose, ToastPurpose::Digest);
    assert_eq!(t.title, "Digest: 5 updates");
    assert_eq!(t.body, "1 review waiting, 1 run failed, 3 tasks completed");
    assert_eq!(t.count, 5);
    assert_eq!(t.link, DeepLink::screen(Screen::Home));
    assert!(!t.critical);
    assert_eq!(p.digest_status().pending, 0);
    assert!(p.flush(at_mins(90), &BG).is_empty(), "sent once");

    // A new batch opens with the next item.
    p.offer(c(NotifyKind::TaskCompleted, "y"), at_mins(100), &BG);
    assert_eq!(p.digest_status().due, Some(at_mins(130).utc));
}

#[test]
fn digest_honours_kind_toggles_retraction_and_send_now() {
    let mut prefs = NotifyPrefs {
        focus: FocusMode::Digest,
        digest_every_mins: 15,
        ..Default::default()
    };
    prefs.kinds.insert(
        NotifyKind::RunStalled,
        KindPrefs {
            toast: false,
            ..NotifyPrefs::default_for(NotifyKind::RunStalled)
        },
    );
    let mut p = NotifyPolicy::new(prefs).unwrap();
    assert_eq!(
        p.offer(c(NotifyKind::RunStalled, "s"), at_mins(0), &BG),
        Decision::Dropped(DropReason::KindOff)
    );
    p.offer(c(NotifyKind::RunFailed, "r1"), at_mins(0), &BG);
    p.offer(c(NotifyKind::RunFailed, "r2"), at_mins(1), &BG);
    assert!(p.retract(NotifyKind::RunFailed, "r1"));
    assert_eq!(p.digest_status().pending, 1);
    let t = p.digest_now(at_mins(2)).unwrap();
    assert_eq!(t.title, "Digest: 1 update");
    assert_eq!(t.body, "1 run failed");
    assert!(p.digest_now(at_mins(3)).is_none());
}

#[test]
fn switching_focus_off_releases_the_waiting_digest() {
    let mut p = with(FocusMode::Digest);
    p.offer(c(NotifyKind::TaskFailed, "t"), at_mins(0), &BG);
    let mut prefs = p.prefs().clone();
    prefs.focus = FocusMode::Off;
    p.set_prefs(prefs).unwrap();
    let out = p.flush(at_mins(1), &BG);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].purpose, ToastPurpose::Digest);

    // To decisions only: what waited is dropped, not toasted.
    let mut p = with(FocusMode::Digest);
    p.offer(c(NotifyKind::TaskFailed, "t"), at_mins(0), &BG);
    let mut prefs = p.prefs().clone();
    prefs.focus = FocusMode::DecisionsOnly;
    p.set_prefs(prefs).unwrap();
    assert!(p.flush(at_mins(60), &BG).is_empty());
    assert_eq!(p.digest_status().pending, 0);
}

#[test]
fn digest_waits_for_quiet_hours_to_end() {
    // Quiet 12:10 to 13:00 (the clock is UTC here).
    let mut p = NotifyPolicy::new(NotifyPrefs {
        focus: FocusMode::Digest,
        quiet_hours: Some(QuietHours {
            start: NaiveTime::from_hms_opt(12, 10, 0).unwrap(),
            end: NaiveTime::from_hms_opt(13, 0, 0).unwrap(),
        }),
        ..Default::default()
    })
    .unwrap();
    p.offer(c(NotifyKind::TaskCompleted, "t"), at_mins(0), &BG);
    // Due at 12:30, inside quiet hours: held.
    assert!(p.flush(at_mins(30), &BG).is_empty());
    assert!(p.flush(at_mins(59), &BG).is_empty());
    let out = p.flush(at_mins(60), &BG);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].purpose, ToastPurpose::Digest);
}

fn waiting(kind: NotifyKind, id: &str, since_mins: i64) -> Waiting {
    Waiting::new(c(kind, id), at_mins(since_mins).utc)
}

#[test]
fn reminders_fire_after_the_wait_and_repeat_per_interval() {
    // Default: 4 hours.
    let mut p = with(FocusMode::Off);
    let w = vec![waiting(NotifyKind::ToolApproval, "a1", 0)];
    assert!(p.remind(&w, at_mins(239), &BG).is_none());
    let t = p.remind(&w, at_mins(240), &BG).unwrap();
    assert_eq!(t.purpose, ToastPurpose::Reminder);
    assert_eq!(t.title, "Still waiting: Approval needed");
    assert_eq!(t.body, "Item a1 (waiting 4 h)");
    assert_eq!(t.link.route().as_deref(), Some("/reviews"));
    // Not again until another 4 hours have passed.
    assert!(p.remind(&w, at_mins(300), &BG).is_none());
    assert!(p.remind(&w, at_mins(479), &BG).is_none());
    assert!(p.remind(&w, at_mins(480), &BG).is_some());
}

#[test]
fn an_item_just_toasted_is_reminded_a_full_interval_later() {
    let mut p = with(FocusMode::Off);
    // Seen for the first time at 5 h (say, after a restart) and toasted then.
    assert!(matches!(
        p.offer(c(NotifyKind::ToolApproval, "a1"), at_mins(300), &BG),
        Decision::Show(_)
    ));
    assert!(p.was_told(NotifyKind::ToolApproval, "a1"));
    let w = vec![waiting(NotifyKind::ToolApproval, "a1", 0)];
    assert!(p.remind(&w, at_mins(301), &BG).is_none());
    assert!(p.remind(&w, at_mins(539), &BG).is_none());
    assert!(p.remind(&w, at_mins(540), &BG).is_some());
    // Not for kinds that are not decisions.
    p.offer(c(NotifyKind::RunFailed, "r1"), at_mins(0), &BG);
    assert!(!p.was_told(NotifyKind::RunFailed, "r1"));
}

#[test]
fn reminders_cover_decisions_only_and_coalesce() {
    let mut p = with(FocusMode::Digest);
    let w = vec![
        waiting(NotifyKind::ToolApproval, "a1", 0),
        waiting(NotifyKind::PlanDecision, "p1", -600),
        waiting(NotifyKind::RunFailed, "r1", -600),
        waiting(NotifyKind::Review, "v1", -600),
        waiting(NotifyKind::ToolApproval, "fresh", 200),
    ];
    let t = p.remind(&w, at_mins(240), &BG).unwrap();
    assert_eq!(t.title, "2 decisions still waiting");
    assert_eq!(
        t.body,
        "The oldest has waited 14 h. Nothing goes ahead until you decide."
    );
    assert_eq!(t.count, 2);
    assert_eq!(t.kind, None);
    assert_eq!(t.link, DeepLink::screen(Screen::Home));
}

#[test]
fn reminders_respect_quiet_hours_off_switch_and_resolution() {
    let quiet = NotifyPrefs {
        quiet_hours: Some(QuietHours {
            start: NaiveTime::from_hms_opt(15, 0, 0).unwrap(),
            end: NaiveTime::from_hms_opt(18, 0, 0).unwrap(),
        }),
        ..Default::default()
    };
    let mut p = NotifyPolicy::new(quiet).unwrap();
    let w = vec![waiting(NotifyKind::ToolApproval, "a1", -60)];
    // 16:00 local: quiet, held back.
    assert!(p.remind(&w, at_mins(240), &BG).is_none());
    // 18:00: quiet hours over, the reminder goes out.
    assert!(p.remind(&w, at_mins(360), &BG).is_some());

    // Off: never.
    let mut p = NotifyPolicy::new(NotifyPrefs {
        remind_after_hours: None,
        ..Default::default()
    })
    .unwrap();
    assert!(p.remind(&w, at_mins(10_000), &BG).is_none());

    // Once decided (no longer waiting), the item is forgotten.
    let mut p = with(FocusMode::Off);
    assert!(p.remind(&w, at_mins(200), &BG).is_some());
    assert!(p.remind(&[], at_mins(210), &BG).is_none());
    // The same id waiting again starts afresh.
    let again = vec![waiting(NotifyKind::ToolApproval, "a1", 220)];
    assert!(p.remind(&again, at_mins(300), &BG).is_none());
}

#[test]
fn a_reminder_never_decides_anything() {
    // However long an approval waits, the policy only ever words toasts:
    // the waiting list is borrowed, nothing in it changes, and every
    // output is a reminder that says the owner still has to decide.
    let mut p = with(FocusMode::DecisionsOnly);
    let w = vec![
        waiting(NotifyKind::ToolApproval, "a1", 0),
        waiting(NotifyKind::PlanDecision, "p1", 0),
    ];
    let before = w.clone();
    let mut sent = 0;
    for hour in 0..=(24 * 30) {
        if let Some(t) = p.remind(&w, at_mins(hour * 60), &BG) {
            assert_eq!(t.purpose, ToastPurpose::Reminder);
            assert!(t.body.contains("until you decide"), "{}", t.body);
            sent += 1;
        }
    }
    assert_eq!(w, before);
    assert_eq!(sent, 24 * 30 / 4, "one every 4 hours, no more");
}
