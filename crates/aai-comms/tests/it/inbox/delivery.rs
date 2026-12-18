//! Who a message reaches, and handling inbox entries.

use super::*;

#[tokio::test]
async fn mentions_come_from_reference_ids_not_from_text() {
    let h = Harness::new().await;
    let (a_id, a) = emp();
    let (b_id, b) = emp();
    let (c_id, c) = emp();
    let team = h.team("t", &[a_id, b_id, c_id]).await;

    // "@c" in the text is just text; only the id in `references` counts.
    let m = h
        .comms
        .post(
            NewMessage::chat(team.id, a, "@c and @b please look")
                .mention(b_id)
                .mention(a_id),
        )
        .await
        .unwrap();

    let inbox = h.comms.inbox(b, &InboxFilter::default()).await.unwrap();
    assert_eq!(inbox.len(), 1);
    let item = &inbox[0];
    assert_eq!(
        (
            item.reason,
            item.message_id,
            item.channel_id,
            item.author,
            item.kind
        ),
        (InboxReason::Mention, m.id, team.id, a, MessageKind::Chat)
    );
    assert_eq!(item.preview, "@c and @b please look");
    assert_eq!(item.recipient, b);
    assert!(item.handled_at.is_none());

    assert_eq!(h.comms.inbox_count(c).await.unwrap(), 0);
    assert_eq!(
        h.comms.inbox_count(a).await.unwrap(),
        0,
        "mentioning yourself does not notify you"
    );
}

#[tokio::test]
async fn mentioning_someone_who_cannot_read_the_channel_is_dropped_not_fatal() {
    let h = Harness::new().await;
    let (a_id, a) = emp();
    let (outsider_id, outsider) = emp();
    // `h.team` channels belong to a company of their own, so a home-company
    // employee is an outsider there.
    let team = h.team("t", &[a_id]).await;
    let outcome = h
        .comms
        .post_with_outcome(NewMessage::chat(team.id, a, "ping").mention(outsider_id))
        .await
        .expect("a mention never fails the post");
    assert_eq!(
        outcome.dropped_mentions,
        vec![DroppedMention {
            employee: outsider_id,
            reason: MentionDropReason::OtherCompany
        }]
    );
    assert!(
        outcome.message.references.mentions.is_empty(),
        "the stored message does not name the dropped mention"
    );
    assert_eq!(h.comms.inbox_count(outsider).await.unwrap(), 0);
    assert!(!h.comms.is_member(team.id, outsider).await.unwrap());
    assert!(matches!(
        h.comms
            .list_messages(team.id, outsider, Default::default())
            .await,
        Err(CommsError::NotAMember { .. })
    ));

    // In an open task discussion anyone can be pulled in.
    let task = TaskId::new();
    h.comms
        .post(
            NewMessage::chat(
                h.comms.task_channel(task).await.unwrap().id,
                a,
                "need your eyes",
            )
            .mention(outsider_id),
        )
        .await
        .unwrap();
    assert_eq!(h.comms.inbox_count(outsider).await.unwrap(), 1);
    assert!(
        h.comms
            .is_member(h.comms.task_channel(task).await.unwrap().id, outsider)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn direct_messages_land_in_the_other_partys_inbox() {
    let h = Harness::new().await;
    let (_, a) = emp();
    let ch = h.comms.direct_channel(Participant::Owner, a).await.unwrap();

    h.comms
        .post(NewMessage::chat(
            ch.id,
            Participant::Owner,
            "How is the release going?",
        ))
        .await
        .unwrap();
    h.comms
        .post(NewMessage::chat(ch.id, a, "On track for Friday."))
        .await
        .unwrap();

    let for_a = h.comms.inbox(a, &InboxFilter::default()).await.unwrap();
    assert_eq!(for_a.len(), 1);
    assert_eq!(
        (for_a[0].reason, for_a[0].author),
        (InboxReason::DirectMessage, Participant::Owner)
    );
    let for_owner = h
        .comms
        .inbox(Participant::Owner, &InboxFilter::default())
        .await
        .unwrap();
    assert_eq!(for_owner.len(), 1);
    assert_eq!(for_owner[0].preview, "On track for Friday.");
}

#[tokio::test]
async fn structured_requests_reach_their_addressee_with_the_most_specific_reason() {
    let h = Harness::new().await;
    let (a_id, a) = emp();
    let (b_id, b) = emp();
    let task = TaskId::new();
    let ch = h.comms.task_channel(task).await.unwrap();

    let review = MessagePayload::ReviewRequest(ReviewRequest {
        task: Some(task),
        reviewer: b,
        summary: "parser".into(),
        artifacts: vec![],
    });
    // Also mentioned: still one entry, filed under the more specific reason.
    h.comms
        .post(NewMessage::structured(ch.id, a, "Please review", review).mention(b_id))
        .await
        .unwrap();
    let approval = MessagePayload::ApprovalRequest(ApprovalRequest {
        task: Some(task),
        approver: Participant::Owner,
        action: "Deploy".into(),
        justification: String::new(),
        risk: None,
    });
    h.comms
        .post(NewMessage::structured(ch.id, a, "May I deploy?", approval))
        .await
        .unwrap();
    let question = MessagePayload::Question(Question {
        task: Some(task),
        question: "Tabs or spaces?".into(),
        addressed_to: Some(b),
        blocking: false,
    });
    h.comms
        .post(NewMessage::structured(ch.id, a, "", question))
        .await
        .unwrap();
    let assignment = MessagePayload::TaskAssignment(TaskAssignment {
        task,
        assignee: b_id,
        assigned_by: a,
        title: "Write the lexer".into(),
        instructions: String::new(),
        deadline: None,
    });
    h.comms
        .post(NewMessage::structured(ch.id, a, "Yours", assignment))
        .await
        .unwrap();
    let escalation = MessagePayload::Escalation(Escalation {
        from: a_id,
        to: b,
        reason: "stuck".into(),
        task: Some(task),
    });
    h.comms
        .post(NewMessage::structured(ch.id, a, "Escalating", escalation))
        .await
        .unwrap();

    let reasons: Vec<InboxReason> = h
        .comms
        .inbox(b, &InboxFilter::default())
        .await
        .unwrap()
        .into_iter()
        .map(|i| i.reason)
        .collect();
    assert_eq!(
        reasons,
        vec![
            InboxReason::Escalation,
            InboxReason::TaskAssignment,
            InboxReason::Question,
            InboxReason::ReviewRequest
        ],
        "newest first"
    );
    let owner: Vec<InboxReason> = h
        .comms
        .inbox(Participant::Owner, &InboxFilter::default())
        .await
        .unwrap()
        .into_iter()
        .map(|i| i.reason)
        .collect();
    assert_eq!(owner, vec![InboxReason::ApprovalRequest]);

    let only_reviews = h
        .comms
        .inbox(
            b,
            &InboxFilter {
                reason: Some(InboxReason::ReviewRequest),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(only_reviews.len(), 1);
    assert_eq!(only_reviews[0].kind, MessageKind::ReviewRequest);
    assert_eq!(
        h.comms
            .inbox(
                b,
                &InboxFilter {
                    limit: 2,
                    ..Default::default()
                }
            )
            .await
            .unwrap()
            .len(),
        2
    );
}

#[tokio::test]
async fn handled_entries_leave_the_inbox() {
    let h = Harness::new().await;
    let (a_id, a) = emp();
    let (b_id, b) = emp();
    let team = h.team("t", &[a_id, b_id]).await;
    for i in 0..3 {
        h.comms
            .post(NewMessage::chat(team.id, a, format!("look {i}")).mention(b_id))
            .await
            .unwrap();
    }
    let inbox = h.comms.inbox(b, &InboxFilter::default()).await.unwrap();
    assert_eq!(h.comms.inbox_count(b).await.unwrap(), 3);

    // Only the recipient can handle an entry.
    assert!(matches!(
        h.comms.mark_handled(a, inbox[0].id).await,
        Err(CommsError::NotFound { .. })
    ));
    h.clock.advance_secs(5);
    h.comms.mark_handled(b, inbox[0].id).await.unwrap();
    h.comms.mark_handled(b, inbox[0].id).await.unwrap();
    assert_eq!(h.comms.inbox_count(b).await.unwrap(), 2);
    assert_eq!(
        h.comms
            .inbox(b, &InboxFilter::default())
            .await
            .unwrap()
            .len(),
        2
    );

    let all = h
        .comms
        .inbox(
            b,
            &InboxFilter {
                include_handled: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(all.len(), 3);
    assert_eq!(
        all.iter().find(|i| i.id == inbox[0].id).unwrap().handled_at,
        Some(h.clock.now())
    );

    assert_eq!(h.comms.mark_all_handled(b).await.unwrap(), 2);
    assert_eq!(h.comms.inbox_count(b).await.unwrap(), 0);
    assert_eq!(h.comms.mark_all_handled(b).await.unwrap(), 0);
}
