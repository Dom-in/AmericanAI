//! Posting, validating, editing and deleting messages.

use super::*;

#[tokio::test]
async fn post_and_get_round_trip_with_references_and_attachments() {
    let h = Harness::new().await;
    let (a_id, a) = emp();
    let (b_id, _) = emp();
    let team = h.team("backend", &[a_id, b_id]).await;
    let task = TaskId::new();
    let first = h
        .comms
        .post(NewMessage::chat(team.id, a, "first"))
        .await
        .unwrap();

    let snippet = Attachment {
        kind: AttachmentKind::CodeSnippet,
        name: "retry.rs".into(),
        media_type: "text/x-rust".into(),
        location: "workspace://backend/src/retry.rs#L10-L42".into(),
        size_bytes: Some(1280),
    };
    let shot = Attachment {
        kind: AttachmentKind::Screenshot,
        name: "failure.png".into(),
        media_type: "image/png".into(),
        location: "artifact://screens/01".into(),
        size_bytes: None,
    };
    let mut live = h.comms.subscribe();
    let posted = h
        .comms
        .post(
            NewMessage::chat(team.id, a, "  See **retry.rs** for the fix  ")
                .mention(b_id)
                .mention(b_id)
                .reference_task(task)
                .reference_message(first.id)
                .attach(snippet.clone())
                .attach(shot.clone()),
        )
        .await
        .unwrap();
    assert!(
        matches!(live.recv().await.unwrap(), CommsEvent::MessagePosted(m) if m.id == posted.id)
    );
    assert!(
        matches!(live.recv().await.unwrap(), CommsEvent::InboxItemAdded(i) if i.message_id == posted.id)
    );

    let got = h.comms.get_message(posted.id, a).await.unwrap();
    assert_eq!(got, posted);
    assert_eq!(
        got.body, "See **retry.rs** for the fix",
        "bodies are trimmed"
    );
    assert_eq!(got.kind, MessageKind::Chat);
    assert_eq!(got.payload, MessagePayload::Chat);
    assert_eq!(got.author, a);
    assert_eq!(got.channel_id, team.id);
    assert_eq!(
        got.references.mentions,
        vec![b_id],
        "duplicate mentions collapse"
    );
    assert_eq!(got.references.tasks, vec![task]);
    assert_eq!(got.references.messages, vec![first.id]);
    assert_eq!(got.attachments, vec![snippet, shot]);
    assert_eq!(got.created_at, h.clock.now());
    assert!(got.edited_at.is_none() && got.thread_root.is_none());
    assert!(got.seq > first.seq);
}

#[tokio::test]
async fn invalid_messages_are_rejected() {
    let h = Harness::with_config(CommsConfig {
        guard: GuardConfig::DISABLED,
        max_body_chars: 20,
        max_attachments: 1,
        ..Default::default()
    })
    .await;
    let (a_id, a) = emp();
    let team = h.team("t", &[a_id]).await;
    let att = |name: &str, location: &str| Attachment {
        kind: AttachmentKind::File,
        name: name.into(),
        media_type: "text/plain".into(),
        location: location.into(),
        size_bytes: None,
    };

    assert!(matches!(
        h.comms.post(NewMessage::chat(team.id, a, "   \n ")).await,
        Err(CommsError::Invalid(_))
    ));
    assert!(matches!(
        h.comms
            .post(NewMessage::chat(team.id, a, "x".repeat(21)))
            .await,
        Err(CommsError::Invalid(_))
    ));
    h.comms
        .post(NewMessage::chat(team.id, a, "é".repeat(20)))
        .await
        .expect("the limit counts characters, not bytes");
    let two = NewMessage::chat(team.id, a, "files")
        .attach(att("a", "l"))
        .attach(att("b", "l"));
    assert!(matches!(
        h.comms.post(two).await,
        Err(CommsError::Invalid(_))
    ));
    assert!(matches!(
        h.comms
            .post(NewMessage::chat(team.id, a, "file").attach(att("a", " ")))
            .await,
        Err(CommsError::Invalid(_))
    ));
    let missing_channel = NewMessage::chat(aai_core::id::ChannelId::new(), a, "hi");
    assert!(matches!(
        h.comms.post(missing_channel).await,
        Err(CommsError::NotFound {
            entity: "channel",
            ..
        })
    ));
    assert!(matches!(
        h.comms.get_message(MessageId::new(), a).await,
        Err(CommsError::NotFound {
            entity: "message",
            ..
        })
    ));
}

#[tokio::test]
async fn edit_is_for_the_author_only() {
    let h = Harness::new().await;
    let (a_id, a) = emp();
    let (b_id, b) = emp();
    let team = h.team("t", &[a_id, b_id]).await;
    let m = h
        .comms
        .post(NewMessage::chat(team.id, a, "teh fix"))
        .await
        .unwrap();

    assert!(matches!(
        h.comms.edit_message(m.id, b, "hijacked").await,
        Err(CommsError::PermissionDenied(_))
    ));
    assert!(matches!(
        h.comms
            .edit_message(m.id, Participant::Owner, "hijacked")
            .await,
        Err(CommsError::PermissionDenied(_))
    ));
    assert!(matches!(
        h.comms.edit_message(m.id, a, "  ").await,
        Err(CommsError::Invalid(_))
    ));

    h.clock.advance_secs(30);
    let mut live = h.comms.subscribe();
    let edited = h.comms.edit_message(m.id, a, "the fix").await.unwrap();
    assert_eq!(edited.body, "the fix");
    assert_eq!(edited.edited_at, Some(h.clock.now()));
    assert_eq!(edited.created_at, m.created_at);
    assert_eq!(edited.seq, m.seq, "editing does not reorder");
    assert!(
        matches!(live.recv().await.unwrap(), CommsEvent::MessageEdited(e) if e.body == "the fix")
    );
}

#[tokio::test]
async fn delete_is_soft_and_hides_the_message_everywhere() {
    let h = Harness::new().await;
    let (a_id, a) = emp();
    let (b_id, b) = emp();
    let team = h.team("t", &[a_id, b_id]).await;
    let keep = h
        .comms
        .post(NewMessage::chat(team.id, a, "keep"))
        .await
        .unwrap();
    let gone = h
        .comms
        .post(NewMessage::chat(team.id, a, "regrettable").mention(b_id))
        .await
        .unwrap();
    let by_owner = h
        .comms
        .post(NewMessage::chat(team.id, a, "owner removes this"))
        .await
        .unwrap();
    assert_eq!(h.comms.inbox_count(b).await.unwrap(), 1);

    assert!(matches!(
        h.comms.delete_message(gone.id, b).await,
        Err(CommsError::PermissionDenied(_))
    ));
    h.comms.delete_message(gone.id, a).await.unwrap();
    h.comms
        .delete_message(by_owner.id, Participant::Owner)
        .await
        .unwrap();

    assert!(matches!(
        h.comms.get_message(gone.id, a).await,
        Err(CommsError::NotFound { .. })
    ));
    assert!(
        matches!(
            h.comms.delete_message(gone.id, a).await,
            Err(CommsError::NotFound { .. })
        ),
        "deleting twice"
    );
    assert!(matches!(
        h.comms.edit_message(gone.id, a, "undo").await,
        Err(CommsError::NotFound { .. })
    ));
    let listed = h
        .comms
        .list_messages(team.id, a, Page::default())
        .await
        .unwrap()
        .messages;
    assert_eq!(
        listed.iter().map(|m| m.id).collect::<Vec<_>>(),
        vec![keep.id]
    );
    assert_eq!(
        h.comms.inbox_count(b).await.unwrap(),
        0,
        "the mention disappears with the message"
    );
    assert_eq!(h.comms.unread_count(team.id, b).await.unwrap(), 1);

    // Soft: the row is retained for audit.
    let (rows, deleted): (i64, i64) = sqlx::query_as(
        "SELECT COUNT(*), COUNT(deleted_at) FROM comms_messages WHERE channel_id = ?",
    )
    .bind(team.id.to_string())
    .fetch_one(h.db.pool())
    .await
    .unwrap();
    assert_eq!((rows, deleted), (3, 2));
}
