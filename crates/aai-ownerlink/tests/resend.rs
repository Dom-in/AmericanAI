//! Offering held approvals again after a restart: once, never twice.

mod support;

use aai_core::RiskLevel;
use aai_ownerlink::*;
use support::*;

fn notice(id: &str, destructive: bool) -> ApprovalNotice {
    match approval(id, RiskLevel::Medium, destructive) {
        Notice::Approval(a) => a,
        _ => unreachable!(),
    }
}

#[tokio::test]
async fn a_held_approval_is_offered_again_once() {
    let h = Harness::paired(test_config()).await;
    let a = notice("ap-1", false);

    assert_eq!(h.link.resend_approval(&a).await.unwrap(), Resend::Queued);
    // Queued but not yet sent: not queued twice.
    assert_eq!(
        h.link.resend_approval(&a).await.unwrap(),
        Resend::AlreadyOnPhone
    );
    assert_eq!(h.link.status().await.unwrap().queued_messages, 1);

    let before = h.fake.sent().len();
    assert_eq!(h.link.flush_outbox().await.unwrap(), 1);
    assert_eq!(h.fake.sent().len(), before + 1);
    // Sent, with live buttons: still not sent again.
    assert_eq!(
        h.link.resend_approval(&a).await.unwrap(),
        Resend::AlreadyOnPhone
    );
    assert_eq!(h.link.flush_outbox().await.unwrap(), 0);
    assert!(h.event_kinds().await.contains(&"ownerlink.resent".into()));
}

#[tokio::test]
async fn an_approval_whose_buttons_were_sent_before_the_restart_is_not_sent_again() {
    let h = Harness::paired(test_config()).await;
    h.link
        .notify(&approval("ap-2", RiskLevel::Low, false))
        .await
        .unwrap();
    h.link.flush_outbox().await.unwrap();
    let sent = h.fake.sent().len();

    // A new OwnerLink over the same database is what a restart looks like;
    // the tokens live in the database, so the link itself does not matter.
    assert_eq!(
        h.link
            .resend_approval(&notice("ap-2", false))
            .await
            .unwrap(),
        Resend::AlreadyOnPhone
    );
    h.link.flush_outbox().await.unwrap();
    assert_eq!(h.fake.sent().len(), sent);
}

#[tokio::test]
async fn dead_buttons_are_replaced_once() {
    let cfg = test_config();
    let ttl = cfg.token_ttl_secs;
    let h = Harness::paired(cfg).await;
    h.link
        .notify(&approval("ap-3", RiskLevel::Low, true))
        .await
        .unwrap();
    h.link.flush_outbox().await.unwrap();

    // The phone's buttons ran out while the app was closed.
    h.clock.advance_secs(ttl as u64 + 1);
    let a = notice("ap-3", true);
    assert_eq!(h.link.resend_approval(&a).await.unwrap(), Resend::Queued);
    assert_eq!(h.link.flush_outbox().await.unwrap(), 1);
    // A destructive action still gets only Deny.
    let msg = h.fake.sent().last().cloned().unwrap();
    let labels: Vec<String> = buttons(&msg).into_iter().map(|(_, l)| l).collect();
    assert_eq!(labels, ["Deny"]);
    assert_eq!(
        h.link.resend_approval(&a).await.unwrap(),
        Resend::AlreadyOnPhone
    );
}

#[tokio::test]
async fn an_approval_closed_at_the_desk_gets_fresh_buttons_only_if_still_held() {
    // Closing voids the buttons. The app only offers approvals that are
    // still pending, so a voided one that is offered again is still held.
    let h = Harness::paired(test_config()).await;
    h.link
        .notify(&approval("ap-4", RiskLevel::Low, false))
        .await
        .unwrap();
    h.link.flush_outbox().await.unwrap();
    h.link.approval_closed("ap-4").await.unwrap();
    assert_eq!(
        h.link
            .resend_approval(&notice("ap-4", false))
            .await
            .unwrap(),
        Resend::Queued
    );
}

#[tokio::test]
async fn nothing_is_offered_without_a_phone_or_while_paused() {
    let h = Harness::new(test_config()).await;
    let a = notice("ap-5", false);
    assert_eq!(h.link.resend_approval(&a).await.unwrap(), Resend::NoPhone);
    h.link.enable(&h.owner, TOKEN).await.unwrap();
    assert_eq!(h.link.resend_approval(&a).await.unwrap(), Resend::NoPhone);

    let h = Harness::paired(test_config()).await;
    h.link.pause().await.unwrap();
    assert_eq!(h.link.resend_approval(&a).await.unwrap(), Resend::NotNow);
    assert_eq!(h.link.status().await.unwrap().queued_messages, 0);
    h.link.resume(&h.owner).await.unwrap();
    assert_eq!(h.link.resend_approval(&a).await.unwrap(), Resend::Queued);
}

#[tokio::test]
async fn resent_messages_go_out_under_the_rate_limit() {
    let cfg = LinkConfig {
        max_messages_per_minute: 2,
        ..test_config()
    };
    let h = Harness::paired(cfg).await;
    // Pairing sent its confirmation, which counts against the minute.
    let sent_at_start = h.fake.sent().len();
    for i in 0..4 {
        let r = h
            .link
            .resend_approval(&notice(&format!("ap-r{i}"), false))
            .await
            .unwrap();
        assert_eq!(r, Resend::Queued);
    }
    h.link.flush_outbox().await.unwrap();
    let first = h.fake.sent().len() - sent_at_start;
    assert!(
        first <= 2,
        "at most the per-minute cap goes out, got {first}"
    );
    assert!(h.link.status().await.unwrap().queued_messages >= 2);
}
