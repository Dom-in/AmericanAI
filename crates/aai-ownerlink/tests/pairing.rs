//! Off by default, setup, pairing, wrong senders, re-pairing, disable.

mod support;

use aai_ownerlink::*;
use aai_security::Role;
use std::time::Duration;
use support::*;

#[tokio::test]
async fn off_by_default_makes_no_network_calls() {
    let h = Harness::new(test_config()).await;
    let s = h.link.status().await.unwrap();
    assert_eq!(s.status, IntegrationStatus::NotSetUp);
    assert_eq!(s.status_label, "Not set up");
    assert!(!s.enabled);
    assert!(!h.link.should_run().await.unwrap());
    assert!(!h.link.notify(&Notice::Test).await.unwrap());
    assert_eq!(h.link.poll_once().await.unwrap(), 0);
    assert_eq!(h.link.flush_outbox().await.unwrap(), 0);
    assert!(matches!(
        h.link.begin_pairing(&h.owner).await,
        Err(LinkError::NotSetUp)
    ));

    let runner = spawn(h.link.clone());
    tokio::time::sleep(Duration::from_millis(300)).await;
    runner.shutdown().await;
    assert_eq!(
        h.fake.requests(),
        0,
        "nothing may be requested before setup"
    );
    assert!(h.stored_secret().is_none());
}

#[tokio::test]
async fn enabled_but_unpaired_does_not_poll_until_pairing_starts() {
    let h = Harness::new(test_config()).await;
    h.link.enable(&h.owner, TOKEN).await.unwrap();
    assert_eq!(h.fake.count("getMe"), 1);
    assert!(!h.link.should_run().await.unwrap());
    assert_eq!(h.link.poll_once().await.unwrap(), 0);
    assert_eq!(h.fake.count("getUpdates"), 0);
    h.link.begin_pairing(&h.owner).await.unwrap();
    assert!(h.link.should_run().await.unwrap());
}

#[tokio::test]
async fn setup_keeps_the_token_only_in_the_secret_store() {
    let h = Harness::new(test_config()).await;
    let s = h.link.enable(&h.owner, TOKEN).await.unwrap();
    assert!(s.enabled && !s.paired);
    assert_eq!(h.stored_secret().as_deref(), Some(TOKEN));
    let stored = h.all_stored_text().await;
    assert!(
        !stored.contains(SECRET_PART),
        "token leaked into the database"
    );
    assert!(stored.contains("ownerlink.telegram.bot_token"));
}

#[tokio::test]
async fn pairing_makes_one_sender_the_owner() {
    let h = Harness::paired(test_config()).await;
    let s = h.link.status().await.unwrap();
    assert_eq!(s.status, IntegrationStatus::Paired);
    assert!(!s.pairing_active);
    assert!(s.sender_fingerprint.is_some());
    let sent = h.fake.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["chat_id"], OWNER);
    assert!(sent[0].get("parse_mode").is_none());
    assert!(
        h.event_kinds()
            .await
            .contains(&"ownerlink.paired".to_string())
    );
}

#[tokio::test]
async fn expired_or_replaced_codes_do_not_pair() {
    let h = Harness::new(test_config()).await;
    h.link.enable(&h.owner, TOKEN).await.unwrap();
    let old = h.link.begin_pairing(&h.owner).await.unwrap();
    h.clock.advance_secs(601);
    assert!(
        !h.link.should_run().await.unwrap(),
        "an expired code stops polling"
    );
    assert!(!h.link.status().await.unwrap().pairing_active);
    h.fake.text(OWNER, &old.code, true);
    assert_eq!(h.link.poll_once().await.unwrap(), 0);
    assert_eq!(h.fake.count("getUpdates"), 0);
    // A new code is issued; the expired one still does not work.
    let fresh = h.link.begin_pairing(&h.owner).await.unwrap();
    assert_ne!(fresh.code, old.code);
    h.link.poll_once().await.unwrap();
    assert!(!h.link.status().await.unwrap().paired);
    // The same code twice: the second use is refused.
    h.fake.text(OWNER, &fresh.code, true);
    h.fake.text(STRANGER, &fresh.code, true);
    h.link.poll_once().await.unwrap();
    h.fake.text(OWNER, "/stop", true);
    h.link.poll_once().await.unwrap();
    assert_eq!(
        h.rec.stops.lock().unwrap().len(),
        1,
        "OWNER paired, STRANGER not"
    );
}
#[tokio::test]
async fn wrong_codes_and_group_chats_are_refused_and_codes_burn() {
    let h = Harness::new(test_config()).await;
    h.link.enable(&h.owner, TOKEN).await.unwrap();
    let code = h.link.begin_pairing(&h.owner).await.unwrap();
    h.fake.text(OWNER, &code.code, false); // group chat
    // Ten counted wrong codes burn it; each sender may try only three, so it
    // takes several senders (one sender alone cannot: see tests/strangers.rs).
    for stranger in [9001, 9002, 9003, 9004] {
        for _ in 0..3 {
            h.fake.text(stranger, "ZZZZZZZZ", true);
        }
    }
    h.fake.text(OWNER, &code.code, true); // too late: the code is burnt
    h.link.poll_once().await.unwrap();
    let s = h.link.status().await.unwrap();
    assert!(!s.paired && !s.pairing_active);
    let kinds = h.event_kinds().await;
    assert!(kinds.contains(&"ownerlink.pairing_burnt".to_string()));
    assert!(
        kinds
            .iter()
            .filter(|k| *k == "ownerlink.rejected_sender")
            .count()
            >= 6
    );
    assert_eq!(h.fake.count("sendMessage"), 0, "nothing is echoed back");
}

#[tokio::test]
async fn other_senders_are_ignored_silently_and_logged() {
    let h = Harness::paired(test_config()).await;
    let before = h.fake.count("sendMessage");
    h.fake.text(STRANGER, "/stop", true);
    h.fake.text(STRANGER, "approve", true);
    h.fake.press(STRANGER, "t:anything", 101);
    h.link.poll_once().await.unwrap();
    h.link.flush_outbox().await.unwrap();
    assert!(h.rec.stops.lock().unwrap().is_empty());
    assert!(h.decisions().is_empty());
    assert!(h.fake.answers().is_empty());
    assert_eq!(h.fake.count("sendMessage"), before);
    let events = h.link.events(50).await.unwrap();
    let rejected: Vec<_> = events
        .iter()
        .filter(|e| e.kind == "ownerlink.rejected_sender")
        .collect();
    assert_eq!(rejected.len(), 3);
    assert!(
        rejected
            .iter()
            .all(|e| e.sender_hash.is_some() && !e.detail.contains("approve"))
    );
    // Mirrored to the app's audit sink.
    assert!(
        h.rec
            .audit
            .lock()
            .unwrap()
            .iter()
            .any(|e| e.kind == "ownerlink.rejected_sender")
    );
}

#[tokio::test]
async fn re_pairing_replaces_the_old_sender() {
    let h = Harness::paired(test_config()).await;
    let code = h.link.begin_pairing(&h.owner).await.unwrap();
    h.fake.text(STRANGER, &code.code, true);
    h.link.poll_once().await.unwrap();
    h.fake.text(OWNER, "/stop", true);
    h.link.poll_once().await.unwrap();
    assert!(
        h.rec.stops.lock().unwrap().is_empty(),
        "the old sender is no longer heard"
    );
    h.fake.text(STRANGER, "/stop", true);
    h.link.poll_once().await.unwrap();
    assert_eq!(h.rec.stops.lock().unwrap().len(), 1);
    let events = h.link.events(50).await.unwrap();
    assert!(
        events
            .iter()
            .any(|e| e.detail.contains("replaced the previous sender"))
    );
}

#[tokio::test]
async fn unpair_and_disable_are_desk_commands() {
    let h = Harness::paired(test_config()).await;
    h.link.unpair(&h.owner).await.unwrap();
    assert!(!h.link.status().await.unwrap().paired);
    assert!(!h.link.notify(&Notice::Test).await.unwrap());

    assert!(matches!(
        h.link.disable(&h.owner, false).await,
        Err(LinkError::NeedsConfirmation)
    ));
    assert!(h.stored_secret().is_some());
    h.link.disable(&h.owner, true).await.unwrap();
    assert!(
        h.stored_secret().is_none(),
        "disabling deletes the stored token"
    );
    let s = h.link.status().await.unwrap();
    assert_eq!(s.status, IntegrationStatus::NotSetUp);
    assert!(!h.link.should_run().await.unwrap());
    let before = h.fake.requests();
    assert_eq!(h.link.poll_once().await.unwrap(), 0);
    assert_eq!(h.fake.requests(), before);
}

#[tokio::test]
async fn pause_stops_traffic_and_resume_restarts_it() {
    let h = Harness::paired(test_config()).await;
    h.link.pause().await.unwrap();
    assert_eq!(
        h.link.status().await.unwrap().status,
        IntegrationStatus::Paused
    );
    assert!(!h.link.notify(&Notice::Test).await.unwrap());
    let before = h.fake.requests();
    h.link.poll_once().await.unwrap();
    assert_eq!(h.fake.requests(), before);
    h.link.resume(&h.owner).await.unwrap();
    h.link.send_test().await.unwrap();
    assert_eq!(h.link.flush_outbox().await.unwrap(), 1);
}

#[tokio::test]
async fn only_a_verified_person_can_set_up_pair_or_resume() {
    let h = Harness::new(test_config()).await;
    let bot = aai_security::Actor::Employee(aai_core::id::EmployeeId::new());
    let sys = aai_security::Actor::System;
    for who in [&bot, &sys] {
        assert!(matches!(
            h.link.enable(who, TOKEN).await,
            Err(LinkError::NotAuthorised)
        ));
    }
    assert!(
        h.stored_secret().is_none(),
        "a refused enable must not store the token"
    );
    h.link.enable(&h.owner, TOKEN).await.unwrap();
    for who in [&bot, &sys] {
        assert!(matches!(
            h.link.begin_pairing(who).await,
            Err(LinkError::NotAuthorised)
        ));
        assert!(matches!(
            h.link.cancel_pairing(who).await,
            Err(LinkError::NotAuthorised)
        ));
        assert!(matches!(
            h.link.unpair(who).await,
            Err(LinkError::NotAuthorised)
        ));
        assert!(matches!(
            h.link.resume(who).await,
            Err(LinkError::NotAuthorised)
        ));
        assert!(matches!(
            h.link.disable(who, true).await,
            Err(LinkError::NotAuthorised)
        ));
    }
    // Pausing stays open to everyone: stopping must always be possible.
    h.link.pause().await.unwrap();
    assert!(
        h.stored_secret().is_some(),
        "a refused disable must keep the credential"
    );
}

#[tokio::test]
async fn only_the_owner_sets_up_pairs_resumes_or_turns_off() {
    let h = Harness::new(test_config()).await;
    let people = desk_people().await;
    let others: Vec<_> = people.iter().filter(|(r, _)| *r != Role::Owner).collect();
    assert_eq!(others.len(), 4);
    for (role, who) in &others {
        let refused = |r: Result<_, LinkError>, what: &str| {
            assert!(
                matches!(r, Err(LinkError::NotAuthorised)),
                "{role:?} {what}"
            );
        };
        refused(h.link.enable(who, TOKEN).await.map(|_| ()), "set up");
    }
    assert!(
        h.stored_secret().is_none(),
        "a refused set-up stores no token"
    );
    let (_, owner) = &people[0];
    h.link.enable(owner, TOKEN).await.unwrap();
    for (role, who) in &others {
        let refused = |r: Result<(), LinkError>, what: &str| {
            assert!(
                matches!(r, Err(LinkError::NotAuthorised)),
                "{role:?} {what}"
            );
        };
        refused(h.link.begin_pairing(who).await.map(|_| ()), "pair");
        refused(
            h.link.enable(who, "999:other-bot-token").await.map(|_| ()),
            "replace the token",
        );
        refused(h.link.cancel_pairing(who).await, "cancel pairing");
        refused(h.link.unpair(who).await, "unpair");
        refused(h.link.resume(who).await, "resume");
        refused(h.link.disable(who, true).await, "turn off");
    }
    assert!(!h.link.status().await.unwrap().pairing_active);
    // The owner still can, and anybody can still pause.
    h.link.begin_pairing(owner).await.unwrap();
    h.link.cancel_pairing(owner).await.unwrap();
    h.link.pause().await.unwrap();
    h.link.resume(owner).await.unwrap();
    assert!(h.stored_secret().is_some());
    h.link.disable(owner, true).await.unwrap();
    assert!(h.stored_secret().is_none());
}
