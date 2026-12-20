//! Reminding the phone of approvals that still wait: after the chosen hours,
//! once per interval, and never as a decision.

mod support;

use aai_core::RiskLevel;
use aai_ownerlink::*;
use aai_security::Clock;
use chrono::Duration;
use support::*;

const HOUR: u64 = 3600;

fn four_hours() -> Duration {
    Duration::hours(4)
}

fn notice(id: &str, destructive: bool) -> ApprovalNotice {
    match approval(id, RiskLevel::Medium, destructive) {
        Notice::Approval(a) => a,
        _ => unreachable!(),
    }
}

#[tokio::test]
async fn a_waiting_approval_is_reminded_about_once_per_interval() {
    let h = Harness::paired(test_config()).await;
    let a = notice("ap-1", false);
    let since = h.clock.now();
    h.link.notify(&Notice::Approval(a.clone())).await.unwrap();
    h.link.flush_outbox().await.unwrap();

    h.clock.advance_secs(4 * HOUR - 1);
    assert_eq!(
        h.link
            .remind_approval(&a, since, four_hours())
            .await
            .unwrap(),
        Reminder::NotDue
    );
    h.clock.advance_secs(1);
    assert_eq!(
        h.link
            .remind_approval(&a, since, four_hours())
            .await
            .unwrap(),
        Reminder::Queued
    );
    // Asked again at once, before and after it went out: nothing more.
    assert_eq!(
        h.link
            .remind_approval(&a, since, four_hours())
            .await
            .unwrap(),
        Reminder::NotDue
    );
    assert_eq!(h.link.flush_outbox().await.unwrap(), 1);
    assert_eq!(
        h.link
            .remind_approval(&a, since, four_hours())
            .await
            .unwrap(),
        Reminder::NotDue
    );
    let msg = h.fake.sent().last().cloned().unwrap();
    let text = msg["text"].as_str().unwrap();
    assert!(text.starts_with("Still waiting for you (4 h)"), "{text}");
    let labels: Vec<String> = buttons(&msg).into_iter().map(|(_, l)| l).collect();
    assert_eq!(labels, ["Allow once", "Deny"]);

    // Still unanswered an interval later: reminded again, nothing decided.
    h.clock.advance_secs(4 * HOUR);
    assert_eq!(
        h.link
            .remind_approval(&a, since, four_hours())
            .await
            .unwrap(),
        Reminder::Queued
    );
    let kinds = h.event_kinds().await;
    assert_eq!(
        kinds.iter().filter(|k| *k == "ownerlink.reminded").count(),
        2
    );
    assert!(!kinds.iter().any(|k| k.starts_with("ownerlink.decision")));
}

#[tokio::test]
async fn an_old_approval_the_phone_was_just_told_about_waits_a_full_interval() {
    let h = Harness::paired(test_config()).await;
    let a = notice("ap-2", true);
    let since = h.clock.now();
    h.clock.advance_secs(10 * HOUR);
    // Offered again after a restart: the phone knows, no reminder on top.
    assert_eq!(h.link.resend_approval(&a).await.unwrap(), Resend::Queued);
    h.link.flush_outbox().await.unwrap();
    h.clock.advance_secs(3 * HOUR);
    assert_eq!(
        h.link
            .remind_approval(&a, since, four_hours())
            .await
            .unwrap(),
        Reminder::NotDue
    );
    h.clock.advance_secs(HOUR);
    assert_eq!(
        h.link
            .remind_approval(&a, since, four_hours())
            .await
            .unwrap(),
        Reminder::Queued
    );
    h.link.flush_outbox().await.unwrap();
    // A destructive action still gets only Deny.
    let msg = h.fake.sent().last().cloned().unwrap();
    let labels: Vec<String> = buttons(&msg).into_iter().map(|(_, l)| l).collect();
    assert_eq!(labels, ["Deny"]);
}

#[tokio::test]
async fn nobody_is_reminded_without_a_phone_or_while_paused() {
    let h = Harness::new(test_config()).await;
    let a = notice("ap-4", false);
    let since = h.clock.now() - Duration::hours(9);
    assert_eq!(
        h.link
            .remind_approval(&a, since, four_hours())
            .await
            .unwrap(),
        Reminder::NoPhone
    );

    let h = Harness::paired(test_config()).await;
    h.link.pause().await.unwrap();
    assert_eq!(
        h.link
            .remind_approval(&a, since, four_hours())
            .await
            .unwrap(),
        Reminder::NotNow
    );
    assert_eq!(h.link.status().await.unwrap().queued_messages, 0);
}
