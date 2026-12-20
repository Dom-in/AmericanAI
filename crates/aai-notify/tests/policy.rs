//! Coalescing, rate limits, focus suppression, de-duplication and kind rules.

use aai_notify::*;
use chrono::{Duration, TimeZone, Utc};

fn at_secs(s: i64) -> Moment {
    let base = Utc.with_ymd_and_hms(2026, 6, 1, 12, 0, 0).unwrap();
    Moment::from_zoned(&(base + Duration::seconds(s)))
}

fn c(kind: NotifyKind, id: &str) -> Candidate {
    Candidate::new(kind, id, format!("Item {id}"))
}

fn shown(d: &Decision) -> &Toast {
    match d {
        Decision::Show(t) => t,
        other => panic!("expected a toast, got {other:?}"),
    }
}

/// Focus mode off: these tests cover the per-kind rules on their own
/// (tests/focus.rs covers the modes).
fn every_kind_at_once() -> NotifyPrefs {
    NotifyPrefs {
        focus: FocusMode::Off,
        ..Default::default()
    }
}

fn policy() -> NotifyPolicy {
    NotifyPolicy::new(every_kind_at_once()).unwrap()
}

const BG: FocusState = FocusState {
    window_focused: false,
    open: None,
};

#[test]
fn first_item_toasts_then_coalesces() {
    let mut p = policy();
    let first = p.offer(c(NotifyKind::ToolApproval, "a1"), at_secs(0), &BG);
    let t = shown(&first);
    assert_eq!(t.title, "Approval needed");
    assert_eq!(t.body, "Item a1");
    assert_eq!(t.link.route().as_deref(), Some("/reviews"));

    let until = at_secs(120).utc;
    for (i, s) in [(2, 10), (3, 20), (4, 30)] {
        assert_eq!(
            p.offer(
                c(NotifyKind::ToolApproval, &format!("a{i}")),
                at_secs(s),
                &BG
            ),
            Decision::Held(HoldReason::Coalescing { until })
        );
    }
    assert!(p.flush(at_secs(119), &BG).is_empty());
    assert_eq!(p.next_due(), Some(until));
    let out = p.flush(at_secs(120), &BG);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].title, "3 approvals waiting");
    assert_eq!(out[0].body, "Open AmericanAI to decide.");
    assert_eq!(out[0].link, DeepLink::screen(Screen::Reviews));
    assert_eq!(out[0].count, 3);
}

#[test]
fn a_single_held_item_is_released_as_itself() {
    let mut p = policy();
    p.offer(c(NotifyKind::RunFailed, "r1"), at_secs(0), &BG);
    p.offer(c(NotifyKind::RunFailed, "r2"), at_secs(5), &BG);
    let out = p.flush(at_secs(120), &BG);
    assert_eq!(out[0].title, "Run failed");
    assert_eq!(out[0].body, "Item r2");
    assert_eq!(out[0].link.route().as_deref(), Some("/agents/r2"));
}

#[test]
fn kinds_coalesce_independently() {
    let mut p = policy();
    assert!(matches!(
        p.offer(c(NotifyKind::ToolApproval, "a"), at_secs(0), &BG),
        Decision::Show(_)
    ));
    assert!(matches!(
        p.offer(c(NotifyKind::RunFailed, "r"), at_secs(1), &BG),
        Decision::Show(_)
    ));
}

#[test]
fn rate_limit_holds_and_releases_after_the_window() {
    let mut prefs = NotifyPrefs::default();
    prefs.kinds.insert(
        NotifyKind::Review,
        KindPrefs {
            toast: true,
            max_per_hour: 2,
            coalesce_secs: 0,
        },
    );
    let mut p = NotifyPolicy::new(prefs).unwrap();
    assert!(matches!(
        p.offer(c(NotifyKind::Review, "1"), at_secs(0), &BG),
        Decision::Show(_)
    ));
    assert!(matches!(
        p.offer(c(NotifyKind::Review, "2"), at_secs(60), &BG),
        Decision::Show(_)
    ));
    let until = at_secs(3600).utc;
    assert_eq!(
        p.offer(c(NotifyKind::Review, "3"), at_secs(120), &BG),
        Decision::Held(HoldReason::RateLimited { until })
    );
    // Further items join the held bucket.
    assert!(matches!(
        p.offer(c(NotifyKind::Review, "4"), at_secs(180), &BG),
        Decision::Held(HoldReason::Coalescing { .. })
    ));
    assert!(p.flush(at_secs(3599), &BG).is_empty());
    let out = p.flush(at_secs(3600), &BG);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].title, "2 reviews waiting");
    // The second toast at t=60 still counts until t=3660: the next item is limited.
    assert!(matches!(
        p.offer(c(NotifyKind::Review, "5"), at_secs(3601), &BG),
        Decision::Held(HoldReason::RateLimited { .. })
    ));
}

#[test]
fn flush_defers_a_rate_limited_bucket() {
    let mut prefs = NotifyPrefs::default();
    prefs.kinds.insert(
        NotifyKind::TaskFailed,
        KindPrefs {
            toast: true,
            max_per_hour: 1,
            coalesce_secs: 30,
        },
    );
    let mut p = NotifyPolicy::new(prefs).unwrap();
    p.offer(c(NotifyKind::TaskFailed, "1"), at_secs(0), &BG);
    p.offer(c(NotifyKind::TaskFailed, "2"), at_secs(10), &BG);
    assert!(p.flush(at_secs(30), &BG).is_empty());
    assert_eq!(p.next_due(), Some(at_secs(3600).utc));
    assert_eq!(p.flush(at_secs(3600), &BG).len(), 1);
}

#[test]
fn focus_suppresses_only_the_open_screen() {
    let mut p = policy();
    let on_reviews = FocusState::focused_on(DeepLink::screen(Screen::Reviews));
    assert_eq!(
        p.offer(c(NotifyKind::ToolApproval, "a"), at_secs(0), &on_reviews),
        Decision::Dropped(DropReason::Focused)
    );
    // A different screen still toasts, even with the window focused.
    assert!(matches!(
        p.offer(c(NotifyKind::RunFailed, "r1"), at_secs(0), &on_reviews),
        Decision::Show(_)
    ));
    // Detail screens match on id too.
    let on_run = FocusState::focused_on(DeepLink::new(Screen::Run, Some("r2")));
    assert_eq!(
        p.offer(c(NotifyKind::RunBlocked, "r2"), at_secs(1), &on_run),
        Decision::Dropped(DropReason::Focused)
    );
    assert!(matches!(
        p.offer(c(NotifyKind::RunBlocked, "r3"), at_secs(1), &on_run),
        Decision::Show(_)
    ));
    // The same screen in a background window does not suppress.
    let unfocused = FocusState {
        window_focused: false,
        open: Some(DeepLink::screen(Screen::Reviews)),
    };
    assert!(matches!(
        p.offer(c(NotifyKind::Review, "v"), at_secs(2), &unfocused),
        Decision::Show(_)
    ));
}

#[test]
fn focus_suppression_can_be_turned_off_and_applies_at_flush() {
    let on_reviews = FocusState::focused_on(DeepLink::screen(Screen::Reviews));
    let prefs = NotifyPrefs {
        suppress_when_focused: false,
        ..every_kind_at_once()
    };
    let mut p = NotifyPolicy::new(prefs).unwrap();
    assert!(matches!(
        p.offer(c(NotifyKind::ToolApproval, "a"), at_secs(0), &on_reviews),
        Decision::Show(_)
    ));

    let mut p = policy();
    p.offer(c(NotifyKind::ToolApproval, "a"), at_secs(0), &BG);
    p.offer(c(NotifyKind::ToolApproval, "b"), at_secs(1), &BG);
    p.offer(c(NotifyKind::ToolApproval, "c"), at_secs(2), &BG);
    assert!(p.flush(at_secs(120), &on_reviews).is_empty());
    assert_eq!(p.held_count(NotifyKind::ToolApproval), 0);
}

#[test]
fn duplicates_and_retraction() {
    let mut p = policy();
    p.offer(c(NotifyKind::ToolApproval, "a"), at_secs(0), &BG);
    assert_eq!(
        p.offer(c(NotifyKind::ToolApproval, "a"), at_secs(5), &BG),
        Decision::Dropped(DropReason::Duplicate)
    );
    p.offer(c(NotifyKind::ToolApproval, "b"), at_secs(6), &BG);
    assert_eq!(
        p.offer(c(NotifyKind::ToolApproval, "b"), at_secs(7), &BG),
        Decision::Dropped(DropReason::Duplicate)
    );
    assert!(p.retract(NotifyKind::ToolApproval, "b"));
    assert!(!p.retract(NotifyKind::ToolApproval, "b"));
    assert!(p.flush(at_secs(300), &BG).is_empty());
    // After the de-duplication window the same id may toast again.
    assert!(matches!(
        p.offer(
            c(NotifyKind::ToolApproval, "a"),
            at_secs(DEDUPE_SECS + 1),
            &BG
        ),
        Decision::Show(_)
    ));
}

#[test]
fn chatty_and_disabled_kinds_never_toast() {
    let mut p = policy();
    for k in NotifyKind::ALL.into_iter().filter(|k| k.is_chatty()) {
        assert_eq!(
            p.offer(c(k, "x"), at_secs(0), &BG),
            Decision::Dropped(DropReason::Chatty)
        );
    }
    assert_eq!(
        p.offer(c(NotifyKind::TaskCompleted, "t"), at_secs(0), &BG),
        Decision::Dropped(DropReason::KindOff)
    );
    let prefs = NotifyPrefs {
        enabled: false,
        ..every_kind_at_once()
    };
    p.set_prefs(prefs).unwrap();
    assert_eq!(
        p.offer(c(NotifyKind::EmergencyStop, "e"), at_secs(0), &BG),
        Decision::Dropped(DropReason::NotificationsOff)
    );
}

#[test]
fn critical_items_skip_coalescing_and_rate_limits() {
    let mut p = policy();
    for i in 0..10 {
        let d = p.offer(
            c(NotifyKind::AllAccountsAuthFailed, &format!("x{i}")),
            at_secs(i),
            &BG,
        );
        assert!(shown(&d).critical);
    }
}

#[test]
fn turning_a_kind_off_drops_what_is_held() {
    let mut p = policy();
    p.offer(c(NotifyKind::RunStalled, "1"), at_secs(0), &BG);
    p.offer(c(NotifyKind::RunStalled, "2"), at_secs(1), &BG);
    let mut prefs = NotifyPrefs::default();
    prefs.kinds.insert(
        NotifyKind::RunStalled,
        KindPrefs {
            toast: false,
            ..NotifyPrefs::default_for(NotifyKind::RunStalled)
        },
    );
    p.set_prefs(prefs).unwrap();
    assert!(p.flush(at_secs(600), &BG).is_empty());
    assert_eq!(p.held_count(NotifyKind::RunStalled), 0);
}

#[test]
fn held_items_are_bounded_but_still_counted() {
    let mut prefs = NotifyPrefs::default();
    prefs.kinds.insert(
        NotifyKind::InboxMessage,
        KindPrefs {
            toast: true,
            max_per_hour: 1,
            coalesce_secs: 3600,
        },
    );
    let mut p = NotifyPolicy::new(prefs).unwrap();
    let n = MAX_HELD_ITEMS + 50;
    for i in 0..=n {
        p.offer(
            c(NotifyKind::InboxMessage, &format!("m{i}")),
            at_secs(0),
            &BG,
        );
    }
    assert_eq!(p.held_count(NotifyKind::InboxMessage) as usize, n);
}

#[test]
fn invalid_prefs_are_rejected() {
    let mut prefs = NotifyPrefs::default();
    prefs.kinds.insert(
        NotifyKind::Progress,
        KindPrefs {
            toast: true,
            max_per_hour: 5,
            coalesce_secs: 0,
        },
    );
    assert!(matches!(
        NotifyPolicy::new(prefs.clone()),
        Err(NotifyError::InvalidPrefs(_))
    ));
    let mut p = policy();
    assert!(p.set_prefs(prefs).is_err());
}

#[test]
fn decisions_serialise_for_the_app() {
    let d = Decision::Dropped(DropReason::Focused);
    assert_eq!(
        serde_json_value(&d),
        r#"{"outcome":"dropped","detail":"focused"}"#
    );
    let h = Decision::Held(HoldReason::QuietHours);
    assert_eq!(
        serde_json_value(&h),
        r#"{"outcome":"held","detail":{"reason":"quiet_hours"}}"#
    );
}

fn serde_json_value(d: &Decision) -> String {
    serde_json::to_string(d).unwrap()
}
