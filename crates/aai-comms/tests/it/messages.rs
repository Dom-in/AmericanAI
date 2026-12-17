use crate::common::{Harness, emp};
use aai_comms::{
    Attachment, AttachmentKind, CommsConfig, CommsError, CommsEvent, GuardConfig, MessageKind,
    MessagePayload, NewMessage, Page, Participant,
};
use aai_core::id::{MessageId, TaskId};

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

#[tokio::test]
async fn threads_collect_replies_under_the_root() {
    let h = Harness::new().await;
    let (a_id, a) = emp();
    let (b_id, b) = emp();
    let team = h.team("t", &[a_id, b_id]).await;
    let other = h.team("other", &[a_id]).await;

    let root = h
        .comms
        .post(NewMessage::chat(team.id, a, "Should we cache this?"))
        .await
        .unwrap();
    let unrelated = h
        .comms
        .post(NewMessage::chat(team.id, b, "lunch?"))
        .await
        .unwrap();
    let r1 = h
        .comms
        .post(NewMessage::chat(team.id, b, "yes, with a TTL").reply_to(root.id))
        .await
        .unwrap();
    // Replying to a reply stays in the same thread.
    let r2 = h
        .comms
        .post(NewMessage::chat(team.id, a, "60s?").reply_to(r1.id))
        .await
        .unwrap();
    assert_eq!(r1.thread_root, Some(root.id));
    assert_eq!(r2.thread_root, Some(root.id));

    let replies = h
        .comms
        .thread(root.id, a, Page::default())
        .await
        .unwrap()
        .messages;
    assert_eq!(
        replies.iter().map(|m| m.id).collect::<Vec<_>>(),
        vec![r1.id, r2.id]
    );
    // Asking by a reply id addresses the same thread.
    assert_eq!(
        h.comms
            .thread(r2.id, a, Page::default())
            .await
            .unwrap()
            .messages
            .len(),
        2
    );

    assert_eq!(h.comms.reply_count(root.id, a).await.unwrap(), 2);
    assert_eq!(
        h.comms
            .get_message(unrelated.id, a)
            .await
            .unwrap()
            .reply_count,
        0
    );
    assert_eq!(h.comms.get_message(r1.id, a).await.unwrap().reply_count, 0);

    let top = h
        .comms
        .list_top_level_messages(team.id, a, Page::default())
        .await
        .unwrap()
        .messages;
    assert_eq!(
        top.iter()
            .map(|m| (m.id, m.reply_count))
            .collect::<Vec<_>>(),
        vec![(root.id, 2), (unrelated.id, 0)]
    );
    assert_eq!(
        h.comms
            .list_messages(team.id, a, Page::default())
            .await
            .unwrap()
            .messages
            .len(),
        4
    );

    // Deleting a reply lowers the count; deleting the root keeps the replies readable.
    h.comms.delete_message(r1.id, b).await.unwrap();
    assert_eq!(h.comms.reply_count(root.id, a).await.unwrap(), 1);
    h.comms.delete_message(root.id, a).await.unwrap();
    assert_eq!(
        h.comms
            .thread(root.id, a, Page::default())
            .await
            .unwrap()
            .messages
            .len(),
        1
    );

    // A reply cannot cross channels or target something that does not exist.
    let cross = h
        .comms
        .post(NewMessage::chat(other.id, a, "elsewhere").reply_to(unrelated.id))
        .await;
    assert!(matches!(cross, Err(CommsError::Invalid(_))));
    let missing = h
        .comms
        .post(NewMessage::chat(team.id, a, "to nothing").reply_to(MessageId::new()))
        .await;
    assert!(matches!(missing, Err(CommsError::NotFound { .. })));
    let to_deleted = h
        .comms
        .post(NewMessage::chat(team.id, a, "to deleted").reply_to(r1.id))
        .await;
    assert!(matches!(to_deleted, Err(CommsError::NotFound { .. })));
}

#[tokio::test]
async fn paging_walks_a_channel_in_both_directions_without_gaps_or_repeats() {
    let h = Harness::new().await;
    let (a_id, a) = emp();
    let team = h.team("t", &[a_id]).await;
    let mut ids = Vec::new();
    for i in 1..=23 {
        ids.push(
            h.comms
                .post(NewMessage::chat(team.id, a, format!("message {i}")))
                .await
                .unwrap()
                .id,
        );
    }

    // Latest page, oldest first inside the page.
    let latest = h
        .comms
        .list_messages(team.id, a, Page::latest(10))
        .await
        .unwrap();
    assert_eq!(
        latest.messages.iter().map(|m| m.id).collect::<Vec<_>>(),
        ids[13..].to_vec()
    );
    assert!(latest.has_more);

    // Walk backwards with `before` cursors.
    let mut seen: Vec<MessageId> = latest.messages.iter().map(|m| m.id).collect();
    let mut cursor = latest.messages[0].id;
    let mut pages = 1;
    loop {
        let page = h
            .comms
            .list_messages(team.id, a, Page::before(cursor, 10))
            .await
            .unwrap();
        assert!(
            page.messages.windows(2).all(|w| w[0].seq < w[1].seq),
            "each page is oldest first"
        );
        let mut older: Vec<MessageId> = page.messages.iter().map(|m| m.id).collect();
        older.extend(seen);
        seen = older;
        pages += 1;
        if !page.has_more {
            break;
        }
        cursor = page.messages[0].id;
    }
    assert_eq!(pages, 3);
    assert_eq!(seen, ids);

    // Walk forwards with `after` cursors.
    let mut forward = Vec::new();
    let mut page = h
        .comms
        .list_messages(team.id, a, Page::after(ids[0], 7))
        .await
        .unwrap();
    loop {
        forward.extend(page.messages.iter().map(|m| m.id));
        if !page.has_more {
            break;
        }
        let last = forward[forward.len() - 1];
        page = h
            .comms
            .list_messages(team.id, a, Page::after(last, 7))
            .await
            .unwrap();
    }
    assert_eq!(forward, ids[1..].to_vec());

    // Edges.
    assert!(
        h.comms
            .list_messages(team.id, a, Page::after(ids[22], 5))
            .await
            .unwrap()
            .messages
            .is_empty()
    );
    let first_page = h
        .comms
        .list_messages(team.id, a, Page::before(ids[0], 5))
        .await
        .unwrap();
    assert!(first_page.messages.is_empty() && !first_page.has_more);
    let exact = h
        .comms
        .list_messages(team.id, a, Page::latest(23))
        .await
        .unwrap();
    assert_eq!(exact.messages.len(), 23);
    assert!(!exact.has_more);
    assert_eq!(
        h.comms
            .list_messages(team.id, a, Page::default())
            .await
            .unwrap()
            .messages
            .len(),
        23,
        "default limit is 50"
    );
    let both = Page {
        before: Some(ids[5]),
        after: Some(ids[1]),
        limit: 5,
    };
    assert!(matches!(
        h.comms.list_messages(team.id, a, both).await,
        Err(CommsError::Invalid(_))
    ));
    assert!(matches!(
        h.comms
            .list_messages(team.id, a, Page::before(MessageId::new(), 5))
            .await,
        Err(CommsError::NotFound { .. })
    ));

    // A deleted message still works as a cursor and is skipped in results.
    h.comms.delete_message(ids[10], a).await.unwrap();
    let after_deleted = h
        .comms
        .list_messages(team.id, a, Page::after(ids[10], 2))
        .await
        .unwrap();
    assert_eq!(
        after_deleted
            .messages
            .iter()
            .map(|m| m.id)
            .collect::<Vec<_>>(),
        vec![ids[11], ids[12]]
    );
    let around = h
        .comms
        .list_messages(team.id, a, Page::after(ids[8], 2))
        .await
        .unwrap();
    assert_eq!(
        around.messages.iter().map(|m| m.id).collect::<Vec<_>>(),
        vec![ids[9], ids[11]]
    );
}

#[tokio::test]
async fn thread_replies_page_too() {
    let h = Harness::new().await;
    let (a_id, a) = emp();
    let team = h.team("t", &[a_id]).await;
    let root = h
        .comms
        .post(NewMessage::chat(team.id, a, "root"))
        .await
        .unwrap();
    let mut replies = Vec::new();
    for i in 0..6 {
        replies.push(
            h.comms
                .post(NewMessage::chat(team.id, a, format!("reply {i}")).reply_to(root.id))
                .await
                .unwrap()
                .id,
        );
    }
    let latest = h.comms.thread(root.id, a, Page::latest(4)).await.unwrap();
    assert_eq!(
        latest.messages.iter().map(|m| m.id).collect::<Vec<_>>(),
        replies[2..].to_vec()
    );
    assert!(latest.has_more);
    let older = h
        .comms
        .thread(root.id, a, Page::before(replies[2], 4))
        .await
        .unwrap();
    assert_eq!(
        older.messages.iter().map(|m| m.id).collect::<Vec<_>>(),
        replies[..2].to_vec()
    );
    assert!(!older.has_more);
}
