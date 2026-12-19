//! Limits on unpaired senders (N20): per-sender rate, global log cap,
//! per-sender pairing budget, pruning, and telling the owner about a burnt code.

mod support;

use support::*;

fn count(events: &[aai_ownerlink::store::StoredEvent], kind: &str) -> usize {
    events.iter().filter(|e| e.kind == kind).count()
}

#[tokio::test]
async fn one_sender_cannot_burn_the_pairing_code() {
    let h = Harness::new(test_config()).await;
    h.link.enable(&h.owner, TOKEN).await.unwrap();
    let code = h.link.begin_pairing(&h.owner).await.unwrap();
    for _ in 0..5 {
        h.fake.text(STRANGER, "ZZZZZZZZ", true);
    }
    h.link.poll_once().await.unwrap();
    assert_eq!(
        h.link.status().await.unwrap().pairing_burnt_at,
        None,
        "the code is still live"
    );
    let events = h.link.events(100).await.unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|e| e.detail.contains("no tries left"))
            .count(),
        2,
        "guesses past the budget are not checked"
    );
    h.fake.text(OWNER, &code.code, true);
    h.link.poll_once().await.unwrap();
    assert!(h.link.status().await.unwrap().paired);
}

#[tokio::test]
async fn a_flooding_sender_is_rate_limited() {
    let h = Harness::paired(test_config()).await;
    for _ in 0..50 {
        h.fake.text(STRANGER, "spam", true);
    }
    h.link.poll_once().await.unwrap();
    let events = h.link.events(200).await.unwrap();
    // Five messages a minute, then one "too many" line, then nothing.
    assert_eq!(count(&events, "ownerlink.rejected_sender"), 6);
    assert!(events[0].detail.contains("too many messages"));
    let audited = h
        .rec
        .audit
        .lock()
        .unwrap()
        .iter()
        .filter(|e| e.kind == "ownerlink.rejected_sender")
        .count();
    assert_eq!(audited, 6, "the audit trail is spared as well");

    h.clock.advance_secs(61);
    h.fake.text(STRANGER, "spam", true);
    h.link.poll_once().await.unwrap();
    let events = h.link.events(200).await.unwrap();
    assert_eq!(count(&events, "ownerlink.rejected_sender"), 7);
}

#[tokio::test]
async fn many_senders_hit_the_global_cap() {
    let h = Harness::paired(test_config()).await;
    for stranger in 0..20 {
        h.fake.text(10_000 + stranger, "hello", true);
    }
    h.link.poll_once().await.unwrap();
    let events = h.link.events(200).await.unwrap();
    assert_eq!(count(&events, "ownerlink.rejected_sender"), 10);
    assert_eq!(count(&events, "ownerlink.rejected_flood"), 1);

    h.clock.advance_secs(61);
    h.fake.text(STRANGER, "hello", true);
    h.link.poll_once().await.unwrap();
    let events = h.link.events(1).await.unwrap();
    assert_eq!(events[0].kind, "ownerlink.rejected_sender");
    assert!(
        events[0]
            .detail
            .contains("(9 earlier events were not logged)"),
        "{}",
        events[0].detail
    );
}

#[tokio::test]
async fn the_owner_is_told_when_a_code_is_burnt() {
    let h = Harness::paired(test_config()).await;
    h.link.begin_pairing(&h.owner).await.unwrap(); // re-pairing
    for stranger in [9001, 9002, 9003, 9004] {
        for _ in 0..3 {
            h.fake.text(stranger, "ZZZZZZZZ", true);
        }
    }
    h.link.poll_once().await.unwrap();
    let s = h.link.status().await.unwrap();
    assert!(!s.pairing_active);
    assert!(s.pairing_burnt_at.is_some());
    assert!(s.paired, "the existing phone stays paired");
    assert!(
        h.rec
            .audit
            .lock()
            .unwrap()
            .iter()
            .any(|e| e.kind == "ownerlink.pairing_burnt")
    );
    assert_eq!(h.link.flush_outbox().await.unwrap(), 1);
    let sent = h.fake.sent();
    let last = sent.last().unwrap();
    assert_eq!(last["chat_id"], OWNER);
    assert!(
        last["text"]
            .as_str()
            .unwrap()
            .contains("too many wrong pairing codes")
    );
    // A new code clears the notice and gives every sender a fresh budget.
    h.link.begin_pairing(&h.owner).await.unwrap();
    let s = h.link.status().await.unwrap();
    assert!(s.pairing_active && s.pairing_burnt_at.is_none());
}

#[tokio::test]
async fn old_stranger_events_are_pruned() {
    let h = Harness::paired(test_config()).await;
    h.fake.text(STRANGER, "old", true);
    h.link.poll_once().await.unwrap();
    h.clock.advance_secs(15 * 24 * 3600);
    h.fake.text(STRANGER, "new", true);
    h.link.poll_once().await.unwrap();
    let events = h.link.events(200).await.unwrap();
    assert_eq!(
        count(&events, "ownerlink.rejected_sender"),
        1,
        "the 15-day-old event is gone"
    );
    assert_eq!(count(&events, "ownerlink.paired"), 1, "other events stay");
}
