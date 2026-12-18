//! Mentions of people who may or may not read the channel.

use super::*;

/// A team channel of the harness's home company.
async fn home_team(h: &Harness, members: &[aai_core::id::EmployeeId]) -> aai_comms::Channel {
    h.comms
        .create_channel(aai_comms::NewChannel {
            company_id: Some(h.dir.home),
            kind: ChannelKind::Team,
            name: "home".into(),
            topic: String::new(),
            created_by: Participant::Owner,
            members: members.iter().map(|e| Participant::Employee(*e)).collect(),
        })
        .await
        .unwrap()
}

#[tokio::test]
async fn mentioning_a_colleague_who_may_read_brings_them_into_the_channel() {
    let h = Harness::new().await;
    let (a_id, a) = emp();
    let (b_id, b) = emp();
    let team = home_team(&h, &[a_id]).await;
    h.comms
        .post(NewMessage::chat(team.id, a, "can you look?").mention(b_id))
        .await
        .expect("a mention of a same-company colleague does not fail the post");
    assert!(h.comms.is_member(team.id, b).await.unwrap());
    let inbox = h.comms.inbox(b, &InboxFilter::default()).await.unwrap();
    assert_eq!(inbox.len(), 1);
    assert_eq!(inbox[0].reason, InboxReason::Mention);
    // They can now read where they were pulled in.
    h.comms
        .list_messages(team.id, b, Default::default())
        .await
        .unwrap();
}

#[tokio::test]
async fn mentions_report_why_they_were_dropped_and_keep_the_rest() {
    let h = Harness::new().await;
    let (a_id, a) = emp();
    let (b_id, b) = emp();
    let (colleague_id, colleague) = emp();
    let (foreign_id, foreign) = emp();
    let (unknown_id, unknown) = emp();
    h.dir
        .place_employee(foreign_id, Some(aai_core::id::CompanyId::new()));
    h.dir.place_employee(unknown_id, None);
    let team = home_team(&h, &[a_id, b_id]).await;
    let outcome = h
        .comms
        .post_with_outcome(
            NewMessage::chat(team.id, a, "all hands")
                .mention(b_id)
                .mention(foreign_id)
                .mention(colleague_id)
                .mention(unknown_id),
        )
        .await
        .unwrap();
    assert_eq!(
        outcome.dropped_mentions,
        vec![
            DroppedMention {
                employee: foreign_id,
                reason: MentionDropReason::OtherCompany
            },
            DroppedMention {
                employee: unknown_id,
                reason: MentionDropReason::CompanyUnknown
            },
        ]
    );
    assert_eq!(
        outcome.message.references.mentions,
        vec![b_id, colleague_id]
    );
    assert_eq!(h.comms.inbox_count(b).await.unwrap(), 1);
    assert_eq!(h.comms.inbox_count(colleague).await.unwrap(), 1);
    assert!(h.comms.is_member(team.id, colleague).await.unwrap());
    for outsider in [foreign, unknown] {
        assert_eq!(h.comms.inbox_count(outsider).await.unwrap(), 0);
        assert!(!h.comms.is_member(team.id, outsider).await.unwrap());
    }
}

#[tokio::test]
async fn a_mention_never_opens_a_direct_conversation_to_a_third_party() {
    let h = Harness::new().await;
    let (_, a) = emp();
    let (_, b) = emp();
    let (c_id, c) = emp();
    let dm = h.comms.direct_channel(a, b).await.unwrap();
    let outcome = h
        .comms
        .post_with_outcome(NewMessage::chat(dm.id, a, "between us").mention(c_id))
        .await
        .unwrap();
    assert_eq!(
        outcome.dropped_mentions,
        vec![DroppedMention {
            employee: c_id,
            reason: MentionDropReason::PrivateConversation
        }]
    );
    assert_eq!(h.comms.inbox_count(c).await.unwrap(), 0);
    assert_eq!(h.comms.inbox_count(b).await.unwrap(), 1);
    assert!(!h.comms.is_member(dm.id, c).await.unwrap());
}

#[tokio::test]
async fn a_structured_request_to_someone_who_cannot_read_still_fails() {
    let h = Harness::new().await;
    let (a_id, a) = emp();
    let (_, outsider) = emp();
    let team = home_team(&h, &[a_id]).await;
    let question = MessagePayload::Question(Question {
        question: "ok?".into(),
        addressed_to: Some(outsider),
        task: None,
        blocking: false,
    });
    let r = h
        .comms
        .post(NewMessage::structured(team.id, a, "ok?", question))
        .await;
    assert!(
        matches!(r, Err(CommsError::NotAMember { participant, .. }) if participant == outsider)
    );
}
