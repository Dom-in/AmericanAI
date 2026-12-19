//! Department channels, dedicated kinds, renaming, archiving and deletion.

use super::*;

#[tokio::test]
async fn department_channel_is_populated_from_the_directory() {
    let h = Harness::new().await;
    let dept = DepartmentId::new();
    let (a_id, a) = emp();
    let (b_id, b) = emp();
    h.dir.set_department(dept, vec![a_id]);

    let ch = h
        .comms
        .create_channel(NewChannel {
            company_id: Some(CompanyId::new()),
            kind: ChannelKind::Department(dept),
            name: "  Engineering  ".into(),
            topic: "All of engineering".into(),
            created_by: Participant::Owner,
            members: vec![],
        })
        .await
        .unwrap();
    assert_eq!(ch.name, "Engineering");
    assert_eq!(ch.kind, ChannelKind::Department(dept));
    assert!(h.comms.is_member(ch.id, a).await.unwrap());
    assert!(!h.comms.is_member(ch.id, b).await.unwrap());

    h.dir.set_department(dept, vec![a_id, b_id]);
    assert_eq!(h.comms.sync_department_members(ch.id).await.unwrap(), 1);
    assert!(h.comms.is_member(ch.id, b).await.unwrap());
    assert_eq!(h.comms.sync_department_members(ch.id).await.unwrap(), 0);

    let mine = h
        .comms
        .list_channels(&ChannelFilter {
            member: Some(b),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(mine.len(), 1);
}

#[tokio::test]
async fn dedicated_kinds_cannot_be_created_generically() {
    let h = Harness::new().await;
    for kind in [
        ChannelKind::Direct,
        ChannelKind::Announcements,
        ChannelKind::Task(TaskId::new()),
    ] {
        let r = h
            .comms
            .create_channel(NewChannel {
                company_id: None,
                kind,
                name: "x".into(),
                topic: String::new(),
                created_by: Participant::Owner,
                members: vec![],
            })
            .await;
        assert!(matches!(r, Err(CommsError::Invalid(_))), "{kind:?}");
    }
    let blank = h
        .comms
        .create_channel(NewChannel {
            company_id: None,
            kind: ChannelKind::Team,
            name: "   ".into(),
            topic: String::new(),
            created_by: Participant::Owner,
            members: vec![],
        })
        .await;
    assert!(matches!(blank, Err(CommsError::Invalid(_))));
}

#[tokio::test]
async fn rename_topic_archive_and_unarchive() {
    let h = Harness::new().await;
    let (a_id, a) = emp();
    let project = ProjectId::new();
    let ch = h
        .comms
        .create_channel(NewChannel {
            company_id: None,
            kind: ChannelKind::Project(project),
            name: "apollo".into(),
            topic: String::new(),
            created_by: a,
            members: vec![],
        })
        .await
        .unwrap();
    assert!(
        h.comms.is_member(ch.id, a).await.unwrap(),
        "the creator is a member"
    );
    let _ = a_id;

    let mut live = h.comms.subscribe();
    let renamed = h.comms.rename_channel(ch.id, "apollo-11").await.unwrap();
    assert_eq!(renamed.name, "apollo-11");
    assert!(
        matches!(live.recv().await.unwrap(), CommsEvent::ChannelUpdated(c) if c.name == "apollo-11")
    );
    assert_eq!(
        h.comms
            .set_channel_topic(ch.id, "Moon landing")
            .await
            .unwrap()
            .topic,
        "Moon landing"
    );
    assert!(matches!(
        h.comms.rename_channel(ch.id, "").await,
        Err(CommsError::Invalid(_))
    ));

    h.comms
        .post(NewMessage::chat(ch.id, a, "before archive"))
        .await
        .unwrap();
    let archived = h.comms.archive_channel(ch.id).await.unwrap();
    assert!(archived.is_archived());
    assert_eq!(
        h.comms.archive_channel(ch.id).await.unwrap().archived_at,
        archived.archived_at,
        "archiving twice keeps the first timestamp"
    );
    assert!(
        matches!(h.comms.post(NewMessage::chat(ch.id, a, "after")).await, Err(CommsError::ChannelArchived(id)) if id == ch.id)
    );
    // History stays readable; the channel leaves default listings.
    assert_eq!(
        h.comms
            .list_messages(ch.id, a, Default::default())
            .await
            .unwrap()
            .messages
            .len(),
        1
    );
    assert!(
        h.comms
            .list_channels(&ChannelFilter::default())
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        h.comms
            .list_channels(&ChannelFilter {
                include_archived: true,
                ..Default::default()
            })
            .await
            .unwrap()
            .len(),
        1
    );

    h.comms.unarchive_channel(ch.id).await.unwrap();
    h.comms
        .post(NewMessage::chat(ch.id, a, "after"))
        .await
        .unwrap();
}

#[tokio::test]
async fn deleting_company_channels_removes_their_content() {
    let h = Harness::new().await;
    let company = CompanyId::new();
    let ann = h.comms.announcements_channel(company).await.unwrap();
    let msg = h
        .comms
        .post(NewMessage::chat(ann.id, Participant::Owner, "hello"))
        .await
        .unwrap();
    let other = h.team("other-company", &[]).await;

    assert_eq!(h.comms.delete_company_channels(company).await.unwrap(), 1);
    assert!(h.comms.get_channel(ann.id).await.unwrap().is_none());
    assert!(matches!(
        h.comms.get_message(msg.id, Participant::Owner).await,
        Err(CommsError::NotFound { .. })
    ));
    assert!(h.comms.get_channel(other.id).await.unwrap().is_some());
    assert!(matches!(
        h.comms.channel(ann.id).await,
        Err(CommsError::NotFound {
            entity: "channel",
            ..
        })
    ));
}
