//! Rate limits, 429 back-off, offsets, credential failures, and no token in
//! any error string.

mod support;

use aai_ownerlink::*;
use serde_json::json;
use support::*;

#[tokio::test]
async fn honours_429_retry_after_without_spinning() {
    let h = Harness::paired(test_config()).await;
    h.fake.fail(
        "sendMessage",
        429,
        json!({"ok": false, "error_code": 429, "description": "Too Many Requests: retry after 30", "parameters": {"retry_after": 30}}),
    );
    h.link.send_test().await.unwrap();
    let err = h.link.flush_outbox().await.unwrap_err();
    assert!(
        matches!(err, LinkError::Channel(ChannelError::RateLimited(30))),
        "{err:?}"
    );
    let before = h.fake.requests();
    // Blocked: no request at all until retry_after has passed.
    assert_eq!(h.link.flush_outbox().await.unwrap(), 0);
    assert!(matches!(
        h.link.poll_once().await,
        Err(LinkError::Channel(ChannelError::RateLimited(_)))
    ));
    h.clock.advance_secs(20);
    assert_eq!(h.link.flush_outbox().await.unwrap(), 0);
    assert_eq!(h.fake.requests(), before);
    h.clock.advance_secs(11);
    assert_eq!(
        h.link.flush_outbox().await.unwrap(),
        1,
        "the message was kept and sent later"
    );
}

#[tokio::test]
async fn caps_outbound_messages_per_minute() {
    let cfg = LinkConfig {
        max_messages_per_minute: 3,
        ..test_config()
    };
    let h = Harness::paired(cfg).await; // pairing confirmation used 1 of 3
    for _ in 0..5 {
        h.link.send_test().await.unwrap();
    }
    assert_eq!(h.link.flush_outbox().await.unwrap(), 2);
    assert_eq!(h.link.status().await.unwrap().queued_messages, 3);
    h.clock.advance_secs(61);
    assert_eq!(h.link.flush_outbox().await.unwrap(), 3);
    assert_eq!(h.link.status().await.unwrap().queued_messages, 0);
}

#[tokio::test]
async fn offsets_confirm_handled_updates() {
    let h = Harness::paired(test_config()).await;
    h.fake.text(OWNER, "hello", true);
    h.link.poll_once().await.unwrap();
    h.link.poll_once().await.unwrap();
    let offsets = h.fake.lock().offsets.clone();
    assert_eq!(offsets[0], None);
    assert_eq!(*offsets.last().unwrap(), Some(3));
    let ignored = h
        .event_kinds()
        .await
        .iter()
        .filter(|k| *k == "ownerlink.ignored_text")
        .count();
    assert_eq!(ignored, 1, "an update is handled once");
}

#[tokio::test]
async fn a_revoked_token_stops_the_link_with_an_error_status() {
    let h = Harness::paired(test_config()).await;
    h.fake.fail(
        "getUpdates",
        401,
        json!({"ok": false, "error_code": 401, "description": "Unauthorized"}),
    );
    let err = h.link.poll_once().await.unwrap_err();
    assert!(matches!(
        err,
        LinkError::Channel(ChannelError::Unauthorized)
    ));
    let s = h.link.status().await.unwrap();
    assert_eq!(s.status, IntegrationStatus::Error);
    assert!(
        !h.link.should_run().await.unwrap(),
        "no retry loop against a refused token"
    );
    let before = h.fake.requests();
    h.link.poll_once().await.unwrap();
    assert_eq!(h.fake.requests(), before);
    h.link.resume(&h.owner).await.unwrap();
    assert!(h.link.should_run().await.unwrap());
}

fn assert_no_token(s: &str) {
    assert!(!s.contains(SECRET_PART), "token leaked: {s}");
    assert!(!s.contains("123456789:"), "bot id leaked: {s}");
}

#[tokio::test]
async fn no_error_string_contains_the_token() {
    // Unreachable server.
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let (fake, _) = serve().await;
    let h = Harness::with_base(fake, &format!("http://127.0.0.1:{port}"), test_config()).await;
    let e = h.link.enable(&h.owner, TOKEN).await.unwrap_err();
    assert_no_token(&e.to_string());
    assert_no_token(&format!("{e:?}"));
    assert!(
        h.stored_secret().is_none(),
        "nothing stored when the check fails"
    );

    // A server that echoes the token in its description and in a 5xx.
    let h = Harness::paired(test_config()).await;
    let echo = format!("bad request for bot{TOKEN} ({SECRET_PART})");
    h.fake.fail(
        "sendMessage",
        400,
        json!({"ok": false, "error_code": 400, "description": echo}),
    );
    h.fake.fail(
        "getUpdates",
        502,
        json!({"ok": false, "error_code": 502, "description": echo}),
    );
    h.link.send_test().await.unwrap();
    let e1 = h.link.flush_outbox().await.unwrap_err();
    let e2 = h.link.poll_once().await.unwrap_err();
    for e in [&e1, &e2] {
        assert_no_token(&e.to_string());
        assert_no_token(&format!("{e:?}"));
    }
    assert!(e1.to_string().contains("<redacted>"));

    // A non-JSON body.
    h.fake.fail("getUpdates", 500, json!("<html>oops</html>"));
    let e3 = h.link.poll_once().await.unwrap_err();
    assert_no_token(&e3.to_string());

    // A wrong token is refused with a fixed message.
    let h2 = Harness::new(test_config()).await;
    let wrong = "987654321:AAWrongTokenWrongTokenWrongToken123456";
    let e4 = h2.link.enable(&h2.owner, wrong).await.unwrap_err();
    assert!(!e4.to_string().contains("AAWrongToken"), "{e4}");
    let e5 = h2
        .link
        .enable(&h2.owner, "not a token at all")
        .await
        .unwrap_err();
    assert!(!e5.to_string().contains("not a token at all"));

    // Nothing in stored events or audit records either.
    assert_no_token(&h.all_stored_text().await);
    for ev in h.rec.audit.lock().unwrap().iter() {
        assert_no_token(&ev.detail);
    }
}

#[tokio::test]
async fn the_runner_delivers_and_shuts_down() {
    let h = Harness::paired(test_config()).await;
    let runner = spawn(h.link.clone());
    h.link.send_test().await.unwrap();
    for _ in 0..50 {
        if h.fake.sent().len() >= 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    runner.shutdown().await;
    assert!(h.fake.sent().len() >= 2);
    // Never spins: an empty poll is followed by a pause.
    assert!(
        h.fake.count("getUpdates") < 20,
        "{}",
        h.fake.count("getUpdates")
    );
}
