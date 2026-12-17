use crate::common::{Harness, emp};
use aai_comms::{CommsError, CommsEvent, PresenceStatus};

#[tokio::test]
async fn presence_defaults_to_offline_and_tracks_last_seen() {
    let h = Harness::new().await;
    let (a, _) = emp();
    let (b, _) = emp();

    let unknown = h.comms.presence(a).await.unwrap();
    assert_eq!(unknown.status, PresenceStatus::Offline);
    assert!(unknown.last_seen_at.is_none() && unknown.updated_at.is_none());

    let mut live = h.comms.subscribe();
    let working = h
        .comms
        .set_presence(a, PresenceStatus::Working, "  Implementing retry logic ")
        .await
        .unwrap();
    assert_eq!(working.status, PresenceStatus::Working);
    assert_eq!(working.status_text, "Implementing retry logic");
    assert_eq!(working.last_seen_at, Some(h.clock.now()));
    assert!(
        matches!(live.recv().await.unwrap(), CommsEvent::PresenceChanged(p) if p.employee_id == a && p.status == PresenceStatus::Working)
    );
    let seen_at = h.clock.now();

    // Going offline keeps the time the employee was last seen.
    h.clock.advance_secs(600);
    let offline = h
        .comms
        .set_presence(a, PresenceStatus::Offline, "")
        .await
        .unwrap();
    assert_eq!(offline.status, PresenceStatus::Offline);
    assert_eq!(offline.last_seen_at, Some(seen_at));
    assert_eq!(offline.updated_at, Some(h.clock.now()));

    // A heartbeat refreshes last-seen without touching the status.
    h.comms
        .set_presence(a, PresenceStatus::Away, "back soon")
        .await
        .unwrap();
    h.clock.advance_secs(60);
    let touched = h.comms.touch_presence(a).await.unwrap();
    assert_eq!(touched.status, PresenceStatus::Away);
    assert_eq!(touched.status_text, "back soon");
    assert_eq!(touched.last_seen_at, Some(h.clock.now()));

    // A first heartbeat from an unknown employee brings them online.
    assert_eq!(
        h.comms.touch_presence(b).await.unwrap().status,
        PresenceStatus::Online
    );
    assert_eq!(h.comms.list_presence().await.unwrap().len(), 2);

    assert!(matches!(
        h.comms
            .set_presence(a, PresenceStatus::Online, &"x".repeat(201))
            .await,
        Err(CommsError::Invalid(_))
    ));
}
