use crate::common::{Harness, emp};
use aai_comms::{
    CommsConfig, CommsError, GuardConfig, MessagePayload, NewMessage, Participant, ProgressUpdate,
};

fn guarded(max_messages: u32, window_secs: u64, duplicate_window_secs: u64) -> CommsConfig {
    CommsConfig {
        guard: GuardConfig {
            max_messages,
            window_secs,
            duplicate_window_secs,
        },
        ..CommsConfig::default()
    }
}

#[tokio::test]
async fn rate_limit_is_per_author_and_per_channel() {
    let h = Harness::with_config(guarded(3, 60, 0)).await;
    let (a_id, a) = emp();
    let (b_id, b) = emp();
    let team = h.team("t", &[a_id, b_id]).await;
    let other = h.team("o", &[a_id]).await;

    for i in 0..3 {
        h.comms
            .post(NewMessage::chat(team.id, a, format!("ping {i}")))
            .await
            .unwrap();
    }
    let limited = h.comms.post(NewMessage::chat(team.id, a, "ping 3")).await;
    assert!(
        matches!(
            limited,
            Err(CommsError::RateLimited {
                max_messages: 3,
                window_secs: 60
            })
        ),
        "{limited:?}"
    );

    // Another author in the same channel, and the same author elsewhere, are unaffected.
    h.comms
        .post(NewMessage::chat(team.id, b, "pong"))
        .await
        .unwrap();
    h.comms
        .post(NewMessage::chat(other.id, a, "different channel"))
        .await
        .unwrap();
    // The human owner is never throttled.
    for i in 0..5 {
        h.comms
            .post(NewMessage::chat(
                team.id,
                Participant::Owner,
                format!("owner {i}"),
            ))
            .await
            .unwrap();
    }
    // The system is: a runaway automation is as noisy as a runaway agent.
    for i in 0..3 {
        h.comms
            .post(NewMessage::chat(
                team.id,
                Participant::System,
                format!("notice {i}"),
            ))
            .await
            .unwrap();
    }
    assert!(matches!(
        h.comms
            .post(NewMessage::chat(team.id, Participant::System, "notice 3"))
            .await,
        Err(CommsError::RateLimited { .. })
    ));

    // The window slides: once it has passed, the author may post again.
    h.clock.advance_secs(59);
    assert!(matches!(
        h.comms
            .post(NewMessage::chat(team.id, a, "still limited"))
            .await,
        Err(CommsError::RateLimited { .. })
    ));
    h.clock.advance_secs(2);
    h.comms
        .post(NewMessage::chat(team.id, a, "allowed again"))
        .await
        .unwrap();

    // Rejected messages were not stored.
    let bodies: Vec<String> = h
        .comms
        .list_messages(team.id, a, Default::default())
        .await
        .unwrap()
        .messages
        .into_iter()
        .map(|m| m.body)
        .collect();
    assert!(!bodies.iter().any(|b| b == "ping 3" || b == "still limited"));
}

#[tokio::test]
async fn an_agent_chatter_loop_is_cut_off() {
    let h = Harness::with_config(guarded(10, 60, 0)).await;
    let (a_id, a) = emp();
    let (b_id, b) = emp();
    let ab = h.comms.direct_channel(a, b).await.unwrap();
    let _ = (a_id, b_id);

    // Two agents thanking each other forever.
    let mut delivered = 0;
    let mut rejected = 0;
    for round in 0..50 {
        let (speaker, text) = if round % 2 == 0 {
            (a, format!("Thanks! ({round})"))
        } else {
            (b, format!("You're welcome! ({round})"))
        };
        match h.comms.post(NewMessage::chat(ab.id, speaker, text)).await {
            Ok(_) => delivered += 1,
            Err(CommsError::RateLimited { .. }) => rejected += 1,
            Err(other) => panic!("unexpected error: {other}"),
        }
    }
    assert_eq!(
        delivered, 20,
        "each agent gets its 10 messages per window and no more"
    );
    assert_eq!(rejected, 30);
}

#[tokio::test]
async fn immediate_duplicates_are_suppressed() {
    let h = Harness::with_config(guarded(0, 0, 30)).await;
    let (a_id, a) = emp();
    let (b_id, b) = emp();
    let team = h.team("t", &[a_id, b_id]).await;
    let other = h.team("o", &[a_id]).await;

    let first = h
        .comms
        .post(NewMessage::chat(team.id, a, "Build is green"))
        .await
        .unwrap();
    let dup = h
        .comms
        .post(NewMessage::chat(team.id, a, "  Build is green "))
        .await;
    assert!(
        matches!(dup, Err(CommsError::DuplicateMessage { window_secs: 30 })),
        "{dup:?}"
    );

    // Not duplicates: another author, another channel, different text, a reply in a thread, a different payload.
    h.comms
        .post(NewMessage::chat(team.id, b, "Build is green"))
        .await
        .unwrap();
    h.comms
        .post(NewMessage::chat(other.id, a, "Build is green"))
        .await
        .unwrap();
    h.comms
        .post(NewMessage::chat(team.id, a, "Build is green!"))
        .await
        .unwrap();
    h.comms
        .post(NewMessage::chat(team.id, a, "Build is green").reply_to(first.id))
        .await
        .unwrap();
    let progress = |pc| {
        MessagePayload::ProgressUpdate(ProgressUpdate {
            task: None,
            percent_complete: Some(pc),
            summary: "s".into(),
            next_steps: vec![],
        })
    };
    h.comms
        .post(NewMessage::structured(team.id, a, "Status", progress(10)))
        .await
        .unwrap();
    h.comms
        .post(NewMessage::structured(team.id, a, "Status", progress(20)))
        .await
        .unwrap();
    assert!(matches!(
        h.comms
            .post(NewMessage::structured(team.id, a, "Status", progress(20)))
            .await,
        Err(CommsError::DuplicateMessage { .. })
    ));

    // After the window the same text is acceptable again.
    h.clock.advance_secs(31);
    h.comms
        .post(NewMessage::chat(team.id, a, "Build is green"))
        .await
        .unwrap();

    // A deleted message does not block a corrected repost.
    let typo = h
        .comms
        .post(NewMessage::chat(team.id, a, "Deploying now"))
        .await
        .unwrap();
    h.comms.delete_message(typo.id, a).await.unwrap();
    h.comms
        .post(NewMessage::chat(team.id, a, "Deploying now"))
        .await
        .unwrap();
}

#[tokio::test]
async fn channels_can_override_the_guard() {
    let h = Harness::with_config(guarded(2, 60, 0)).await;
    let (a_id, a) = emp();
    let strict = h.team("strict", &[a_id]).await;
    let busy = h.team("busy", &[a_id]).await;

    let updated = h
        .comms
        .set_channel_guard(
            busy.id,
            Some(GuardConfig {
                max_messages: 5,
                window_secs: 60,
                duplicate_window_secs: 0,
            }),
        )
        .await
        .unwrap();
    assert_eq!(updated.guard.unwrap().max_messages, 5);
    for i in 0..5 {
        h.comms
            .post(NewMessage::chat(busy.id, a, format!("log line {i}")))
            .await
            .unwrap();
    }
    assert!(matches!(
        h.comms.post(NewMessage::chat(busy.id, a, "one more")).await,
        Err(CommsError::RateLimited {
            max_messages: 5,
            ..
        })
    ));

    for i in 0..2 {
        h.comms
            .post(NewMessage::chat(strict.id, a, format!("m {i}")))
            .await
            .unwrap();
    }
    assert!(matches!(
        h.comms.post(NewMessage::chat(strict.id, a, "m 2")).await,
        Err(CommsError::RateLimited {
            max_messages: 2,
            ..
        })
    ));

    // Removing the override returns the channel to the service default.
    h.comms
        .set_channel_guard(busy.id, Some(GuardConfig::DISABLED))
        .await
        .unwrap();
    h.comms
        .post(NewMessage::chat(busy.id, a, "unlimited"))
        .await
        .unwrap();
    assert!(
        h.comms
            .set_channel_guard(busy.id, None)
            .await
            .unwrap()
            .guard
            .is_none()
    );
    assert!(matches!(
        h.comms
            .post(NewMessage::chat(busy.id, a, "limited again"))
            .await,
        Err(CommsError::RateLimited {
            max_messages: 2,
            ..
        })
    ));
}

#[tokio::test]
async fn default_guard_is_on() {
    let h = Harness::with_config(CommsConfig::default()).await;
    let (a_id, a) = emp();
    let team = h.team("t", &[a_id]).await;
    h.comms
        .post(NewMessage::chat(team.id, a, "same"))
        .await
        .unwrap();
    assert!(matches!(
        h.comms.post(NewMessage::chat(team.id, a, "same")).await,
        Err(CommsError::DuplicateMessage { .. })
    ));
    let mut accepted = 1;
    for i in 0..40 {
        if h.comms
            .post(NewMessage::chat(team.id, a, format!("burst {i}")))
            .await
            .is_ok()
        {
            accepted += 1;
        }
    }
    assert_eq!(accepted, 30);
}
