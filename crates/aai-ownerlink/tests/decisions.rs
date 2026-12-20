//! Approvals from the phone: tokens, critical actions, free text, /stop.

mod support;

use aai_core::RiskLevel;
use aai_ownerlink::*;
use support::*;

fn last_sent(h: &Harness) -> serde_json::Value {
    h.fake.sent().last().cloned().expect("a message was sent")
}

#[tokio::test]
async fn allow_once_is_applied_once_and_tokens_are_single_use() {
    let h = Harness::paired(test_config()).await;
    assert!(
        h.link
            .notify(&approval("ap-1", RiskLevel::Medium, false))
            .await
            .unwrap()
    );
    assert_eq!(h.link.flush_outbox().await.unwrap(), 1);
    let msg = last_sent(&h);
    assert!(msg.get("parse_mode").is_none(), "no parse mode");
    let text = msg["text"].as_str().unwrap();
    assert!(text.contains("Run the build") && text.contains("Ada (Engineer)"));
    assert!(text.contains("cargo build --release") && text.contains("Risk: medium"));
    let b = buttons(&msg);
    assert_eq!(
        b.iter().map(|(_, l)| l.as_str()).collect::<Vec<_>>(),
        ["Allow once", "Deny"]
    );
    assert!(b.iter().all(|(d, _)| d.len() <= 64 && d.starts_with("t:")));
    let mid = msg["message_id"].as_i64().unwrap();

    h.fake.press(OWNER, &b[0].0, mid);
    h.link.poll_once().await.unwrap();
    let d = h.decisions();
    assert_eq!(d.len(), 1);
    assert_eq!(d[0].approval_id, "ap-1");
    assert_eq!(d[0].approval_kind, "tool_call");
    assert_eq!(d[0].verdict, PhoneVerdict::AllowOnce);
    assert_eq!(d[0].channel, ChannelKind::Telegram);
    assert_eq!(d[0].sender_hash.len(), 64);
    assert_eq!(h.fake.answers().last().unwrap()["text"], "Allowed once.");

    // Reusing the same button, or the sibling Deny, does nothing.
    h.fake.press(OWNER, &b[0].0, mid);
    h.fake.press(OWNER, &b[1].0, mid);
    h.link.poll_once().await.unwrap();
    assert_eq!(h.decisions().len(), 1);
    let events = h.link.events(50).await.unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|e| e.kind == "ownerlink.decision_refused")
            .count(),
        2
    );
    let decision = events
        .iter()
        .find(|e| e.kind == "ownerlink.decision")
        .unwrap();
    assert_eq!(decision.approval_id.as_deref(), Some("ap-1"));
    assert_eq!(
        decision.sender_hash.as_deref(),
        Some(d[0].sender_hash.as_str())
    );
    // Raw tokens are never stored.
    assert!(!h.all_stored_text().await.contains(&b[0].0[2..]));
}

#[tokio::test]
async fn expired_tokens_are_refused() {
    let h = Harness::paired(test_config()).await;
    h.link
        .notify(&approval("ap-2", RiskLevel::Low, false))
        .await
        .unwrap();
    h.link.flush_outbox().await.unwrap();
    let msg = last_sent(&h);
    let b = buttons(&msg);
    h.clock.advance_secs(1801);
    h.fake
        .press(OWNER, &b[0].0, msg["message_id"].as_i64().unwrap());
    h.link.poll_once().await.unwrap();
    assert!(h.decisions().is_empty());
    let refused = h.link.events(10).await.unwrap();
    assert!(
        refused
            .iter()
            .any(|e| e.kind == "ownerlink.decision_refused" && e.detail == "token expired")
    );
    assert!(
        h.fake.answers().last().unwrap()["text"]
            .as_str()
            .unwrap()
            .contains("desk")
    );
}

#[tokio::test]
async fn tokens_only_work_on_their_own_message_and_until_closed() {
    let h = Harness::paired(test_config()).await;
    h.link
        .notify(&approval("ap-3", RiskLevel::Low, false))
        .await
        .unwrap();
    h.link
        .notify(&approval("ap-4", RiskLevel::Low, false))
        .await
        .unwrap();
    h.link.flush_outbox().await.unwrap();
    let sent = h.fake.sent();
    let (m3, m4) = (&sent[sent.len() - 2], &sent[sent.len() - 1]);
    // ap-3's button replayed on ap-4's message.
    h.fake
        .press(OWNER, &buttons(m3)[0].0, m4["message_id"].as_i64().unwrap());
    // Forged data.
    h.fake.press(
        OWNER,
        "t:AAAAAAAAAAAAAAAAAAAAAA",
        m4["message_id"].as_i64().unwrap(),
    );
    h.fake
        .press(OWNER, "approve ap-4", m4["message_id"].as_i64().unwrap());
    h.link.poll_once().await.unwrap();
    assert!(h.decisions().is_empty());
    // Decided at the desk: the phone buttons die.
    h.link.approval_closed("ap-4").await.unwrap();
    h.fake
        .press(OWNER, &buttons(m4)[0].0, m4["message_id"].as_i64().unwrap());
    h.link.poll_once().await.unwrap();
    assert!(h.decisions().is_empty());
}

#[tokio::test]
async fn critical_and_destructive_actions_cannot_be_approved_from_the_phone() {
    let h = Harness::paired(test_config()).await;
    for (id, risk, destructive) in [
        ("crit", RiskLevel::Critical, false),
        ("del", RiskLevel::High, true),
    ] {
        h.link
            .notify(&approval(id, risk, destructive))
            .await
            .unwrap();
        h.link.flush_outbox().await.unwrap();
        let msg = last_sent(&h);
        assert!(
            msg["text"]
                .as_str()
                .unwrap()
                .contains("approve at your desk")
        );
        let b = buttons(&msg);
        assert_eq!(b.len(), 1, "only Deny is offered");
        assert_eq!(b[0].1, "Deny");
        h.fake
            .press(OWNER, &b[0].0, msg["message_id"].as_i64().unwrap());
    }
    h.link.poll_once().await.unwrap();
    let d = h.decisions();
    assert_eq!(d.len(), 2);
    assert!(d.iter().all(|d| d.verdict == PhoneVerdict::Deny));
    assert!(!phone_may_approve(RiskLevel::Critical, false));
    assert!(!phone_may_approve(RiskLevel::Low, true));
    assert!(phone_may_approve(RiskLevel::High, false));
}

#[tokio::test]
async fn free_text_never_approves() {
    let h = Harness::paired(test_config()).await;
    h.link
        .notify(&approval("ap-5", RiskLevel::Low, false))
        .await
        .unwrap();
    h.link.flush_outbox().await.unwrap();
    for t in ["approve", "yes", "Allow once", "/approve ap-5", "ok"] {
        h.fake.text(OWNER, t, true);
    }
    h.link.poll_once().await.unwrap();
    assert!(h.decisions().is_empty());
    let kinds = h.event_kinds().await;
    assert_eq!(
        kinds
            .iter()
            .filter(|k| *k == "ownerlink.ignored_text")
            .count(),
        5
    );
}

#[tokio::test]
async fn stop_engages_the_emergency_stop_and_voids_buttons() {
    let h = Harness::paired(test_config()).await;
    h.link
        .notify(&approval("ap-6", RiskLevel::Low, false))
        .await
        .unwrap();
    h.link.flush_outbox().await.unwrap();
    let msg = last_sent(&h);
    h.fake.text(OWNER, "/stop", true);
    h.link.poll_once().await.unwrap();
    let stops = h.rec.stops.lock().unwrap().clone();
    assert_eq!(stops.len(), 1);
    assert_eq!(stops[0].channel, ChannelKind::Telegram);
    assert!(
        h.event_kinds()
            .await
            .contains(&"ownerlink.stop".to_string())
    );
    assert!(
        h.rec
            .audit
            .lock()
            .unwrap()
            .iter()
            .any(|e| e.kind == "ownerlink.stop")
    );
    h.link.flush_outbox().await.unwrap();
    assert!(
        last_sent(&h)["text"]
            .as_str()
            .unwrap()
            .contains("Release it at your desk")
    );
    // Buttons sent before the stop no longer count.
    h.fake.press(
        OWNER,
        &buttons(&msg)[0].0,
        msg["message_id"].as_i64().unwrap(),
    );
    h.link.poll_once().await.unwrap();
    assert!(h.decisions().is_empty());
}

#[tokio::test]
async fn a_locked_app_refuses_phone_decisions_but_not_stop() {
    let h = Harness::paired(test_config()).await;
    h.rec
        .locked
        .store(true, std::sync::atomic::Ordering::SeqCst);
    for (id, button) in [("ap-7", 0), ("ap-8", 1)] {
        h.link
            .notify(&approval(id, RiskLevel::Low, false))
            .await
            .unwrap();
        h.link.flush_outbox().await.unwrap();
        let msg = last_sent(&h);
        // Allow once, then Deny: both are refused while locked.
        h.fake.press(
            OWNER,
            &buttons(&msg)[button].0,
            msg["message_id"].as_i64().unwrap(),
        );
        h.link.poll_once().await.unwrap();
        assert_eq!(h.fake.answers().last().unwrap()["text"], LOCKED_REPLY);
    }
    assert!(h.decisions().is_empty());
    let refusals: Vec<_> = h
        .rec
        .audit
        .lock()
        .unwrap()
        .iter()
        .filter(|e| e.kind == "ownerlink.decision_refused")
        .map(|e| (e.approval_id.clone(), e.detail.clone()))
        .collect();
    assert_eq!(
        refusals,
        [
            (
                Some("ap-7".into()),
                "refused: the app is locked".to_string()
            ),
            (
                Some("ap-8".into()),
                "refused: the app is locked".to_string()
            ),
        ]
    );

    // The emergency stop still works while locked.
    h.fake.text(OWNER, "/stop", true);
    h.link.poll_once().await.unwrap();
    assert_eq!(h.rec.stops.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn untrusted_text_is_plain_redacted_and_capped() {
    let h = Harness::paired(test_config()).await;
    let mut n = approval("ap-7", RiskLevel::Low, false);
    if let Notice::Approval(a) = &mut n {
        a.title = "<b>*urgent*</b> [click](http://evil.example)\u{202e}".into();
        a.action_summary = format!(
            "export TOKEN=ghp_{} && {}",
            "a".repeat(36),
            "x".repeat(5000)
        );
    }
    h.link.notify(&n).await.unwrap();
    h.link.flush_outbox().await.unwrap();
    let msg = last_sent(&h);
    assert!(msg.get("parse_mode").is_none());
    assert_eq!(msg["link_preview_options"]["is_disabled"], true);
    let text = msg["text"].as_str().unwrap();
    assert!(!text.contains('\u{202e}'));
    assert!(!text.contains(&"a".repeat(36)), "secret redacted: {text}");
    assert!(text.chars().count() <= text::MAX_MESSAGE_CHARS);
}

fn stops(h: &Harness) -> usize {
    h.rec.stops.lock().unwrap().len()
}

async fn sql(h: &Harness, statement: &'static str) {
    sqlx::query(statement).execute(h.db.pool()).await.unwrap();
}

#[tokio::test]
async fn the_answer_to_stop_says_when_it_was_not_saved() {
    let h = Harness::paired(test_config()).await;
    h.rec
        .stop_unsaved
        .store(true, std::sync::atomic::Ordering::SeqCst);
    h.fake.text(OWNER, "/stop", true);
    h.link.poll_once().await.unwrap();
    h.link.flush_outbox().await.unwrap();
    assert_eq!(last_sent(&h)["text"], text::STOPPED_NOT_SAVED_TEXT);
}

#[tokio::test]
async fn stop_works_and_is_answered_once_when_nothing_can_be_written() {
    let h = Harness::paired(test_config()).await;
    h.rec
        .stop_unsaved
        .store(true, std::sync::atomic::Ordering::SeqCst);
    // An expired pairing code is cleared when a text is read; that write
    // must not come before the stop either.
    h.link.begin_pairing(&h.owner).await.unwrap();
    h.clock.advance_secs(24 * 3600);
    for statement in [
        "CREATE TRIGGER no_outbox BEFORE INSERT ON owner_link_outbox BEGIN SELECT RAISE(FAIL, 'full'); END",
        "CREATE TRIGGER no_channel BEFORE UPDATE ON owner_link_channels BEGIN SELECT RAISE(FAIL, 'full'); END",
    ] {
        sql(&h, statement).await;
    }
    let before = h.fake.sent().len();
    // This one fails (its answer cannot be queued) and must not hold up the stop.
    h.fake.text(OWNER, "hello", true);
    h.fake.text(OWNER, "/stop", true);

    // The message cannot be confirmed, so it is read again: no second stop
    // and no second answer.
    for _ in 0..3 {
        assert!(h.link.poll_once().await.is_err());
        assert_eq!(stops(&h), 1);
        assert_eq!(h.fake.sent().len(), before + 1);
        assert_eq!(last_sent(&h)["text"], text::STOPPED_NOT_SAVED_TEXT);
    }

    sql(&h, "DROP TRIGGER no_outbox").await;
    sql(&h, "DROP TRIGGER no_channel").await;
    h.link.poll_once().await.unwrap();
    assert_eq!(stops(&h), 1);
    // The next "/stop" is a new one.
    h.fake.text(OWNER, "/stop", true);
    h.link.poll_once().await.unwrap();
    assert_eq!(stops(&h), 2);
}

#[tokio::test]
async fn stop_is_read_while_the_queue_cannot_be_written() {
    let h = Harness::paired(test_config()).await;
    h.link
        .notify(&approval("ap-9", RiskLevel::Low, false))
        .await
        .unwrap();
    sql(
        &h,
        "CREATE TRIGGER no_tokens BEFORE INSERT ON owner_link_tokens BEGIN SELECT RAISE(FAIL, 'full'); END",
    )
    .await;
    assert!(h.link.flush_outbox().await.is_err());
    h.fake.text(OWNER, "/stop", true);
    let runner = spawn(h.link.clone());
    for _ in 0..500 {
        if stops(&h) == 1 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    runner.shutdown().await;
    assert_eq!(stops(&h), 1);
}
