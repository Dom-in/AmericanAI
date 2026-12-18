use crate::common::{Harness, emp};
use aai_comms::{
    ChannelFilter, ChannelKind, CommsError, CommsEvent, NewChannel, NewMessage, Participant,
};
use aai_core::id::{CompanyId, DepartmentId, ProjectId, TaskId};

#[tokio::test]
async fn direct_channel_is_unique_per_unordered_pair() {
    let h = Harness::new().await;
    let (_, a) = emp();
    let (_, b) = emp();
    let (_, c) = emp();

    let ab = h.comms.direct_channel(a, b).await.unwrap();
    let ba = h.comms.direct_channel(b, a).await.unwrap();
    assert_eq!(ab.id, ba.id, "the pair is unordered");
    assert_eq!(ab.kind, ChannelKind::Direct);

    let ac = h.comms.direct_channel(a, c).await.unwrap();
    assert_ne!(ab.id, ac.id);
    let owner_a = h.comms.direct_channel(Participant::Owner, a).await.unwrap();
    assert_ne!(owner_a.id, ab.id);
    assert_eq!(
        h.comms
            .direct_channel(a, Participant::Owner)
            .await
            .unwrap()
            .id,
        owner_a.id
    );

    let members: Vec<Participant> = h
        .comms
        .members(ab.id)
        .await
        .unwrap()
        .into_iter()
        .map(|m| m.participant)
        .collect();
    assert_eq!(members.len(), 2);
    assert!(members.contains(&a) && members.contains(&b));

    let direct = h
        .comms
        .list_channels(&ChannelFilter {
            kind: Some("direct"),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(direct.len(), 3);
}

#[tokio::test]
async fn concurrent_get_or_create_yields_one_channel() {
    let h = Harness::new().await;
    let (_, a) = emp();
    let (_, b) = emp();
    let task = TaskId::new();
    let (d1, d2, t1, t2) = tokio::join!(
        h.comms.direct_channel(a, b),
        h.comms.direct_channel(b, a),
        h.comms.task_channel(task),
        h.comms.task_channel(task)
    );
    assert_eq!(d1.unwrap().id, d2.unwrap().id);
    assert_eq!(t1.unwrap().id, t2.unwrap().id);
}

#[tokio::test]
async fn direct_channels_reject_degenerate_pairs_and_membership_changes() {
    let h = Harness::new().await;
    let (_, a) = emp();
    let (_, b) = emp();
    let (_, c) = emp();
    assert!(matches!(
        h.comms.direct_channel(a, a).await,
        Err(CommsError::Invalid(_))
    ));
    assert!(matches!(
        h.comms.direct_channel(a, Participant::System).await,
        Err(CommsError::Invalid(_))
    ));

    let ab = h.comms.direct_channel(a, b).await.unwrap();
    assert!(matches!(
        h.comms.add_member(ab.id, c).await,
        Err(CommsError::Invalid(_))
    ));
    assert!(matches!(
        h.comms.remove_member(ab.id, a).await,
        Err(CommsError::Invalid(_))
    ));
    assert!(matches!(
        h.comms.rename_channel(ab.id, "secret").await,
        Err(CommsError::Invalid(_))
    ));
}

#[tokio::test]
async fn a_direct_conversation_stays_between_its_two_members() {
    let h = Harness::new().await;
    let (_, a) = emp();
    let (_, b) = emp();
    let (_, c) = emp();
    let ab = h.comms.direct_channel(a, b).await.unwrap();
    h.comms
        .post(NewMessage::chat(ab.id, a, "between us"))
        .await
        .unwrap();

    // A third employee can neither post nor read.
    assert!(matches!(
        h.comms.post(NewMessage::chat(ab.id, c, "hi")).await,
        Err(CommsError::NotAMember { .. })
    ));
    assert!(matches!(
        h.comms.list_messages(ab.id, c, Default::default()).await,
        Err(CommsError::NotAMember { .. })
    ));
    // The owner can audit but not inject messages; neither can the system.
    assert_eq!(
        h.comms
            .list_messages(ab.id, Participant::Owner, Default::default())
            .await
            .unwrap()
            .messages
            .len(),
        1
    );
    assert!(matches!(
        h.comms
            .post(NewMessage::chat(ab.id, Participant::Owner, "hi"))
            .await,
        Err(CommsError::NotAMember { .. })
    ));
    assert!(matches!(
        h.comms
            .post(NewMessage::chat(ab.id, Participant::System, "hi"))
            .await,
        Err(CommsError::NotAMember { .. })
    ));
}

#[tokio::test]
async fn task_channel_is_one_per_task() {
    let h = Harness::new().await;
    let t1 = TaskId::new();
    let t2 = TaskId::new();
    assert!(h.comms.find_task_channel(t1).await.unwrap().is_none());
    let c1 = h.comms.task_channel(t1).await.unwrap();
    assert_eq!(c1.kind, ChannelKind::Task(t1));
    assert_eq!(h.comms.task_channel(t1).await.unwrap().id, c1.id);
    assert_ne!(h.comms.task_channel(t2).await.unwrap().id, c1.id);
    assert_eq!(
        h.comms.find_task_channel(t1).await.unwrap().unwrap().id,
        c1.id
    );

    // The company is looked up and recorded even on the compatibility path.
    assert_eq!(c1.company_id, Some(h.dir.home));

    // A task the directory does not place takes the company it is given.
    let company = CompanyId::new();
    let unplaced = TaskId::new();
    h.dir.place_task(unplaced, None);
    let c3 = h
        .comms
        .task_channel_in(unplaced, Some(company))
        .await
        .unwrap();
    assert_eq!(c3.company_id, Some(company));
}

#[tokio::test]
async fn non_members_cannot_post_or_read_team_channels() {
    let h = Harness::new().await;
    let (a_id, a) = emp();
    let (_, outsider) = emp();
    let team = h.team("backend", &[a_id]).await;
    let posted = h
        .comms
        .post(NewMessage::chat(team.id, a, "hello team"))
        .await
        .unwrap();

    let denied = h
        .comms
        .post(NewMessage::chat(team.id, outsider, "let me in"))
        .await;
    assert!(
        matches!(denied, Err(CommsError::NotAMember { participant, channel }) if participant == outsider && channel == team.id)
    );
    assert!(matches!(
        h.comms
            .list_messages(team.id, outsider, Default::default())
            .await,
        Err(CommsError::NotAMember { .. })
    ));
    assert!(matches!(
        h.comms
            .list_top_level_messages(team.id, outsider, Default::default())
            .await,
        Err(CommsError::NotAMember { .. })
    ));
    assert!(matches!(
        h.comms.get_message(posted.id, outsider).await,
        Err(CommsError::NotAMember { .. })
    ));
    assert!(matches!(
        h.comms
            .thread(posted.id, outsider, Default::default())
            .await,
        Err(CommsError::NotAMember { .. })
    ));
    assert!(matches!(
        h.comms.unread_count(team.id, outsider).await,
        Err(CommsError::NotAMember { .. })
    ));
    assert!(matches!(
        h.comms.mark_read(team.id, outsider, None).await,
        Err(CommsError::NotAMember { .. })
    ));
    assert!(matches!(
        h.comms.latest_summary(team.id, outsider).await,
        Err(CommsError::NotAMember { .. })
    ));

    // Joining grants access; leaving revokes it.
    assert!(h.comms.add_member(team.id, outsider).await.unwrap());
    assert!(
        !h.comms.add_member(team.id, outsider).await.unwrap(),
        "adding twice reports no change"
    );
    h.comms
        .post(NewMessage::chat(team.id, outsider, "thanks"))
        .await
        .unwrap();
    assert_eq!(
        h.comms
            .list_messages(team.id, outsider, Default::default())
            .await
            .unwrap()
            .messages
            .len(),
        2
    );
    assert!(h.comms.remove_member(team.id, outsider).await.unwrap());
    assert!(matches!(
        h.comms
            .post(NewMessage::chat(team.id, outsider, "again"))
            .await,
        Err(CommsError::NotAMember { .. })
    ));

    // Owner and system have implicit access without being listed as members.
    h.comms
        .post(NewMessage::chat(team.id, Participant::System, "notice"))
        .await
        .unwrap();
    assert!(
        h.comms
            .get_message(posted.id, Participant::Owner)
            .await
            .is_ok()
    );
    assert!(matches!(
        h.comms.add_member(team.id, Participant::System).await,
        Err(CommsError::Invalid(_))
    ));
}

#[tokio::test]
async fn announcements_need_permission_from_the_directory() {
    let h = Harness::new().await;
    let company = CompanyId::new();
    let (ceo_id, ceo) = emp();
    let (_, specialist) = emp();
    h.dir.allow_announce(ceo_id);

    let ann = h.comms.announcements_channel(company).await.unwrap();
    assert_eq!(ann.kind, ChannelKind::Announcements);
    assert_eq!(
        h.comms.announcements_channel(company).await.unwrap().id,
        ann.id,
        "one per company"
    );
    assert_ne!(
        h.comms
            .announcements_channel(CompanyId::new())
            .await
            .unwrap()
            .id,
        ann.id
    );
    h.comms.add_member(ann.id, specialist).await.unwrap();

    h.comms
        .post(NewMessage::chat(
            ann.id,
            Participant::Owner,
            "Welcome everyone",
        ))
        .await
        .unwrap();
    h.comms
        .post(NewMessage::chat(ann.id, ceo, "Q2 goals are set"))
        .await
        .unwrap();
    let denied = h
        .comms
        .post(NewMessage::chat(ann.id, specialist, "me too"))
        .await;
    assert!(
        matches!(denied, Err(CommsError::PermissionDenied(_))),
        "members may read announcements but not post: {denied:?}"
    );

    // The specialist can read what was announced.
    assert_eq!(
        h.comms
            .list_messages(ann.id, specialist, Default::default())
            .await
            .unwrap()
            .messages
            .len(),
        2
    );
}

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
