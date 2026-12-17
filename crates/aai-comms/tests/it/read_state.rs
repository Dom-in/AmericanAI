use crate::common::{Harness, emp};
use aai_comms::{CommsError, NewMessage, Participant};

#[tokio::test]
async fn unread_counts_follow_the_read_marker() {
    let h = Harness::new().await;
    let (a_id, a) = emp();
    let (b_id, b) = emp();
    let team = h.team("t", &[a_id, b_id]).await;
    let other = h.team("o", &[a_id, b_id]).await;

    let m1 = h
        .comms
        .post(NewMessage::chat(team.id, a, "one"))
        .await
        .unwrap();
    let m2 = h
        .comms
        .post(NewMessage::chat(team.id, a, "two"))
        .await
        .unwrap();
    let m3 = h
        .comms
        .post(NewMessage::chat(team.id, a, "three"))
        .await
        .unwrap();
    h.comms
        .post(NewMessage::chat(team.id, b, "mine"))
        .await
        .unwrap();
    h.comms
        .post(NewMessage::chat(other.id, a, "elsewhere"))
        .await
        .unwrap();

    assert_eq!(
        h.comms.unread_count(team.id, b).await.unwrap(),
        3,
        "own messages are never unread"
    );
    assert_eq!(h.comms.unread_count(team.id, a).await.unwrap(), 1);
    assert_eq!(h.comms.total_unread(b).await.unwrap(), 4);
    assert!(h.comms.read_state(team.id, b).await.unwrap().is_none());

    let state = h
        .comms
        .mark_read(team.id, b, Some(m2.id))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(state.last_read_message_id, m2.id);
    assert_eq!(h.comms.unread_count(team.id, b).await.unwrap(), 1);

    // The marker never moves backwards.
    let state = h
        .comms
        .mark_read(team.id, b, Some(m1.id))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(state.last_read_message_id, m2.id);
    assert_eq!(h.comms.unread_count(team.id, b).await.unwrap(), 1);

    let per_channel = h.comms.unread_counts(b).await.unwrap();
    assert_eq!(per_channel.len(), 2);
    let team_row = per_channel
        .iter()
        .find(|c| c.channel_id == team.id)
        .unwrap();
    assert_eq!(
        (team_row.unread, team_row.last_read_message_id),
        (1, Some(m2.id))
    );
    let other_row = per_channel
        .iter()
        .find(|c| c.channel_id == other.id)
        .unwrap();
    assert_eq!(
        (other_row.unread, other_row.last_read_message_id),
        (1, None)
    );

    // Mark everything read.
    h.comms.mark_read(team.id, b, None).await.unwrap();
    assert_eq!(h.comms.unread_count(team.id, b).await.unwrap(), 0);
    assert_eq!(h.comms.total_unread(b).await.unwrap(), 1);

    // New traffic shows up again; deleted messages do not count.
    let m5 = h
        .comms
        .post(NewMessage::chat(team.id, a, "four"))
        .await
        .unwrap();
    h.comms
        .post(NewMessage::chat(team.id, a, "five"))
        .await
        .unwrap();
    assert_eq!(h.comms.unread_count(team.id, b).await.unwrap(), 2);
    h.comms.delete_message(m5.id, a).await.unwrap();
    assert_eq!(h.comms.unread_count(team.id, b).await.unwrap(), 1);
    let _ = m3;
}

#[tokio::test]
async fn mark_read_validates_its_target() {
    let h = Harness::new().await;
    let (a_id, a) = emp();
    let team = h.team("t", &[a_id]).await;
    let other = h.team("o", &[a_id]).await;
    assert!(
        h.comms.mark_read(team.id, a, None).await.unwrap().is_none(),
        "nothing to mark in an empty channel"
    );
    let elsewhere = h
        .comms
        .post(NewMessage::chat(other.id, a, "x"))
        .await
        .unwrap();
    assert!(matches!(
        h.comms.mark_read(team.id, a, Some(elsewhere.id)).await,
        Err(CommsError::Invalid(_))
    ));
    assert!(matches!(
        h.comms
            .mark_read(team.id, a, Some(aai_core::id::MessageId::new()))
            .await,
        Err(CommsError::NotFound { .. })
    ));
}

#[tokio::test]
async fn totals_cover_memberships_and_skip_archived_channels() {
    let h = Harness::new().await;
    let (a_id, a) = emp();
    let team = h.team("t", &[a_id]).await;
    let not_mine = h.team("n", &[]).await;
    h.comms
        .post(NewMessage::chat(team.id, Participant::Owner, "for a"))
        .await
        .unwrap();
    h.comms
        .post(NewMessage::chat(
            not_mine.id,
            Participant::Owner,
            "not for a",
        ))
        .await
        .unwrap();

    assert_eq!(h.comms.total_unread(a).await.unwrap(), 1);
    // The owner created both channels, so is a member of both, but wrote everything.
    assert_eq!(h.comms.total_unread(Participant::Owner).await.unwrap(), 0);

    h.comms.archive_channel(team.id).await.unwrap();
    assert_eq!(h.comms.total_unread(a).await.unwrap(), 0);

    // Leaving a channel drops the read state with the membership.
    h.comms.unarchive_channel(team.id).await.unwrap();
    h.comms.mark_read(team.id, a, None).await.unwrap();
    h.comms.remove_member(team.id, a).await.unwrap();
    assert!(h.comms.read_state(team.id, a).await.unwrap().is_none());
}
