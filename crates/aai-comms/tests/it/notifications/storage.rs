//! Storing, reading back, listing and paging notifications.

use super::*;

#[tokio::test]
async fn notify_stores_and_reads_back() {
    let f = fixture().await;
    let task = TaskId::new();
    let employee = EmployeeId::new();
    let mut live = f.svc.subscribe();

    let new = NewNotification::new(
        NotificationKind::TaskCompleted,
        Severity::Success,
        "  Task completed: Ship installer ",
    )
    .body("All 41 tests pass.")
    .entities(EntityRefs {
        task: Some(task),
        employee: Some(employee),
        ..Default::default()
    });
    let d = delivered(f.svc.notify(new).await.unwrap());
    assert!(d.toast, "task completion toasts by default");
    let n = &d.notification;
    assert_eq!(
        (n.kind, n.severity),
        (NotificationKind::TaskCompleted, Severity::Success)
    );
    assert_eq!(n.title, "Task completed: Ship installer");
    assert_eq!(n.body, "All 41 tests pass.");
    assert_eq!(
        n.entities,
        EntityRefs {
            task: Some(task),
            employee: Some(employee),
            ..Default::default()
        }
    );
    assert_eq!(n.created_at, f.clock.now());
    assert!(n.read_at.is_none() && n.dismissed_at.is_none());

    assert_eq!(&f.svc.get(n.id).await.unwrap(), n);
    assert_eq!(live.recv().await.unwrap(), d);
    assert_eq!(f.svc.unread_count().await.unwrap(), 1);

    let untitled = NewNotification::new(NotificationKind::SystemNotice, Severity::Info, "   ");
    assert!(matches!(
        f.svc.notify(untitled).await,
        Err(CommsError::Invalid(_))
    ));
    assert!(matches!(
        f.svc.get(NotificationId::new()).await,
        Err(CommsError::NotFound { .. })
    ));
}

#[tokio::test]
async fn list_is_unread_first_then_newest_with_filters_and_paging() {
    let f = fixture().await;
    let task = TaskId::new();
    let account = AccountId::new();
    let mut ids = Vec::new();
    let specs = [
        (
            NotificationKind::TaskCompleted,
            Severity::Success,
            EntityRefs {
                task: Some(task),
                ..Default::default()
            },
        ),
        (
            NotificationKind::AgentFailed,
            Severity::Warning,
            EntityRefs {
                task: Some(task),
                ..Default::default()
            },
        ),
        (
            NotificationKind::UsageLimitReached,
            Severity::Warning,
            EntityRefs {
                account: Some(account),
                ..Default::default()
            },
        ),
        (
            NotificationKind::CriticalIssue,
            Severity::Critical,
            EntityRefs::default(),
        ),
        (
            NotificationKind::AgentResumed,
            Severity::Info,
            EntityRefs::default(),
        ),
    ];
    for (i, (kind, severity, entities)) in specs.into_iter().enumerate() {
        f.clock.advance_secs(10);
        ids.push(
            delivered(
                f.svc
                    .notify(
                        NewNotification::new(kind, severity, format!("n{i}")).entities(entities),
                    )
                    .await
                    .unwrap(),
            )
            .notification
            .id,
        );
    }
    let order =
        |list: Vec<aai_comms::Notification>| list.into_iter().map(|n| n.id).collect::<Vec<_>>();
    let all = NotificationFilter::default();

    assert_eq!(
        order(f.svc.list(&all).await.unwrap()),
        vec![ids[4], ids[3], ids[2], ids[1], ids[0]]
    );

    // Reading the two newest pushes them below the unread ones.
    f.clock.advance_secs(10);
    let read = f.svc.mark_read(ids[4]).await.unwrap();
    assert_eq!(read.read_at, Some(f.clock.now()));
    f.svc.mark_read(ids[3]).await.unwrap();
    f.clock.advance_secs(10);
    assert_eq!(
        f.svc.mark_read(ids[4]).await.unwrap().read_at,
        read.read_at,
        "reading twice keeps the first timestamp"
    );
    assert_eq!(
        order(f.svc.list(&all).await.unwrap()),
        vec![ids[2], ids[1], ids[0], ids[4], ids[3]]
    );
    assert_eq!(f.svc.unread_count().await.unwrap(), 3);

    // Paging.
    assert_eq!(
        order(
            f.svc
                .list(&NotificationFilter {
                    limit: 2,
                    ..Default::default()
                })
                .await
                .unwrap()
        ),
        vec![ids[2], ids[1]]
    );
    assert_eq!(
        order(
            f.svc
                .list(&NotificationFilter {
                    limit: 2,
                    offset: 2,
                    ..Default::default()
                })
                .await
                .unwrap()
        ),
        vec![ids[0], ids[4]]
    );
    assert_eq!(
        order(
            f.svc
                .list(&NotificationFilter {
                    limit: 2,
                    offset: 4,
                    ..Default::default()
                })
                .await
                .unwrap()
        ),
        vec![ids[3]]
    );

    // Keyset paging walks the same order, across the unread/read boundary.
    for limit in [1, 2, 3] {
        let mut walked = Vec::new();
        let mut after = None;
        loop {
            let page = f
                .svc
                .list(&NotificationFilter {
                    limit,
                    after,
                    ..Default::default()
                })
                .await
                .unwrap();
            after = page.last().map(aai_comms::NotificationCursor::after);
            let n = page.len();
            walked.extend(order(page));
            if n < limit as usize {
                break;
            }
        }
        assert_eq!(
            walked,
            vec![ids[2], ids[1], ids[0], ids[4], ids[3]],
            "limit {limit}"
        );
    }

    // Filters.
    assert_eq!(
        order(
            f.svc
                .list(&NotificationFilter {
                    unread_only: true,
                    ..Default::default()
                })
                .await
                .unwrap()
        ),
        vec![ids[2], ids[1], ids[0]]
    );
    assert_eq!(
        order(
            f.svc
                .list(&NotificationFilter {
                    task: Some(task),
                    ..Default::default()
                })
                .await
                .unwrap()
        ),
        vec![ids[1], ids[0]]
    );
    assert_eq!(
        order(
            f.svc
                .list(&NotificationFilter {
                    account: Some(account),
                    ..Default::default()
                })
                .await
                .unwrap()
        ),
        vec![ids[2]]
    );
    assert_eq!(
        order(
            f.svc
                .list(&NotificationFilter {
                    kinds: vec![
                        NotificationKind::AgentFailed,
                        NotificationKind::CriticalIssue
                    ],
                    ..Default::default()
                })
                .await
                .unwrap()
        ),
        vec![ids[1], ids[3]]
    );
    assert_eq!(
        order(
            f.svc
                .list(&NotificationFilter {
                    min_severity: Some(Severity::Warning),
                    ..Default::default()
                })
                .await
                .unwrap()
        ),
        vec![ids[2], ids[1], ids[3]]
    );
    assert_eq!(
        order(
            f.svc
                .list(&NotificationFilter {
                    min_severity: Some(Severity::Warning),
                    task: Some(task),
                    unread_only: true,
                    ..Default::default()
                })
                .await
                .unwrap()
        ),
        vec![ids[1]]
    );

    // Dismissing hides a notification and stops it counting as unread.
    let dismissed = f.svc.dismiss(ids[2]).await.unwrap();
    assert_eq!(dismissed.dismissed_at, Some(f.clock.now()));
    assert_eq!(
        order(f.svc.list(&all).await.unwrap()),
        vec![ids[1], ids[0], ids[4], ids[3]]
    );
    assert_eq!(
        f.svc
            .list(&NotificationFilter {
                include_dismissed: true,
                ..Default::default()
            })
            .await
            .unwrap()
            .len(),
        5
    );
    assert_eq!(f.svc.unread_count().await.unwrap(), 2);

    // Read all.
    assert_eq!(f.svc.mark_all_read().await.unwrap(), 2);
    assert_eq!(f.svc.unread_count().await.unwrap(), 0);
    assert_eq!(f.svc.mark_all_read().await.unwrap(), 0);
    assert!(
        f.svc
            .list(&NotificationFilter {
                unread_only: true,
                ..Default::default()
            })
            .await
            .unwrap()
            .is_empty()
    );

    assert!(matches!(
        f.svc.mark_read(NotificationId::new()).await,
        Err(CommsError::NotFound { .. })
    ));
    assert!(matches!(
        f.svc.dismiss(NotificationId::new()).await,
        Err(CommsError::NotFound { .. })
    ));
}
