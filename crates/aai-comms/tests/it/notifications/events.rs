//! Flapping accounts, bus events and published notifications.

use super::*;

#[tokio::test]
async fn a_flapping_account_does_not_spam() {
    let f = fixture().await;
    let account = AccountId::new();
    let other = AccountId::new();
    let flap = |account| {
        NewNotification::new(
            NotificationKind::UsageLimitReached,
            Severity::Warning,
            "Usage limit reached",
        )
        .body("account \"main\" is now unavailable")
        .entities(EntityRefs {
            account: Some(account),
            ..Default::default()
        })
    };

    let first = delivered(f.svc.notify(flap(account)).await.unwrap()).notification;
    for _ in 0..5 {
        f.clock.advance_secs(60);
        let out = f.svc.notify(flap(account)).await.unwrap();
        assert_eq!(
            out,
            NotifyOutcome::Suppressed(SuppressReason::Duplicate { existing: first.id })
        );
    }
    // A different entity, a different kind, or different wording is a different notification.
    delivered(f.svc.notify(flap(other)).await.unwrap());
    delivered(
        f.svc
            .notify(NewNotification {
                kind: NotificationKind::CriticalIssue,
                ..flap(account)
            })
            .await
            .unwrap(),
    );
    delivered(
        f.svc
            .notify(NewNotification {
                body: "another reason".into(),
                ..flap(account)
            })
            .await
            .unwrap(),
    );
    assert_eq!(f.svc.unread_count().await.unwrap(), 4);

    // Dismissing or reading the original does not reopen the floodgate inside the window.
    f.svc.dismiss(first.id).await.unwrap();
    assert!(matches!(
        f.svc.notify(flap(account)).await.unwrap(),
        NotifyOutcome::Suppressed(SuppressReason::Duplicate { .. })
    ));

    // After the window (10 minutes by default, measured from the recorded one) it is news again.
    f.clock.advance_secs(301);
    let second = delivered(f.svc.notify(flap(account)).await.unwrap()).notification;
    assert_ne!(second.id, first.id);

    // An explicit key collapses differently worded reports of one condition.
    let a = NewNotification::new(
        NotificationKind::TaskCompleted,
        Severity::Success,
        "Task completed: A",
    )
    .dedupe_key("task_completed:42");
    let b = NewNotification::new(
        NotificationKind::TaskCompleted,
        Severity::Success,
        "Agent finished A",
    )
    .dedupe_key("task_completed:42");
    let kept = delivered(f.svc.notify(a).await.unwrap()).notification;
    assert_eq!(
        f.svc.notify(b.clone()).await.unwrap(),
        NotifyOutcome::Suppressed(SuppressReason::Duplicate { existing: kept.id })
    );

    // The window is a preference; zero turns de-duplication off.
    f.svc
        .set_preferences(&NotificationPreferences {
            dedupe_window_secs: 0,
            ..Default::default()
        })
        .await
        .unwrap();
    delivered(f.svc.notify(b).await.unwrap());
}

#[tokio::test]
async fn bus_events_become_notifications() {
    let f = fixture().await;
    let task = TaskId::new();
    let completed = Event::new(
        EventKind::TaskStatusChanged,
        "Task \"Ship installer\" completed",
        json!({"task_id": task, "status": "completed", "title": "Ship installer"}),
    );
    let d = delivered(f.svc.notify_event(&completed).await.unwrap().unwrap());
    assert_eq!(d.notification.kind, NotificationKind::TaskCompleted);
    assert_eq!(d.notification.entities.task, Some(task));

    // The runtime's own completion event for the same task is the same news.
    let agent_done = Event::new(
        EventKind::AgentCompleted,
        "Agent finished",
        json!({"task_id": task}),
    );
    assert!(matches!(
        f.svc.notify_event(&agent_done).await.unwrap(),
        Some(NotifyOutcome::Suppressed(SuppressReason::Duplicate { .. }))
    ));
    // Routine events produce nothing.
    assert!(
        f.svc
            .notify_event(&Event::new(
                EventKind::TaskCreated,
                "created",
                json!({"task_id": task})
            ))
            .await
            .unwrap()
            .is_none()
    );

    // The forwarder does the same for everything published on the bus.
    let mut live = f.svc.subscribe();
    let forwarder = tokio::spawn(f.svc.clone().forward_bus_events());
    tokio::task::yield_now().await;
    f.bus.publish(Event::new(
        EventKind::ModelRequestCompleted,
        "noise",
        json!({}),
    ));
    f.bus.publish(Event::new(
        EventKind::EmergencyStop,
        "Emergency stop",
        json!({}),
    ));
    let got = tokio::time::timeout(std::time::Duration::from_secs(5), live.recv())
        .await
        .expect("forwarder delivered")
        .unwrap();
    assert_eq!(got.notification.kind, NotificationKind::CriticalIssue);
    assert_eq!(got.notification.severity, Severity::Critical);
    forwarder.abort();
    assert_eq!(
        f.svc
            .list(&NotificationFilter::default())
            .await
            .unwrap()
            .len(),
        2
    );
}

#[tokio::test]
async fn event_notifications_name_the_employee() {
    let f = fixture().await;
    let company = aai_core::id::CompanyId::new();
    let employee = EmployeeId::new();
    sqlx::query("INSERT INTO companies (id, name, created_at, updated_at) VALUES (?, 'Acme', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')")
        .bind(company.to_string())
        .execute(f.db.pool())
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO employees (id, company_id, name, title, role_kind, status, created_at)
         VALUES (?, ?, 'Ada Lovelace', 'Engineer', 'specialist', 'active', '2026-01-01T00:00:00Z')",
    )
    .bind(employee.to_string())
    .bind(company.to_string())
    .execute(f.db.pool())
    .await
    .unwrap();
    let held = Event::new(
        EventKind::AgentBlocked,
        "Approval needed: delete notes.txt",
        json!({"reason": "tool_approval_required", "tool": "fs.delete", "risk": "high",
               "employee_id": employee, "approval_id": "a-1"}),
    );
    let d = delivered(f.svc.notify_event(&held).await.unwrap().unwrap());
    assert_eq!(d.notification.title, "Approval needed: Ada Lovelace");
    assert_eq!(
        d.notification.body,
        "Ada Lovelace asked to use fs.delete (high risk): delete notes.txt. Nothing runs until you approve it."
    );

    // An unknown employee: the notification still goes out, without a name.
    let stranger = Event::new(
        EventKind::AgentBlocked,
        "Approval needed: run: cargo test",
        json!({"reason": "tool_approval_required", "tool": "cargo.run", "employee_id": EmployeeId::new()}),
    );
    let d = delivered(f.svc.notify_event(&stranger).await.unwrap().unwrap());
    assert_eq!(d.notification.title, "Approval needed");
    assert!(
        d.notification
            .body
            .starts_with("An AI employee asked to use cargo.run: run: cargo test.")
    );
}

#[tokio::test]
async fn a_recorded_notification_is_published_with_ids_only() {
    let f = fixture().await;
    let mut events = f.bus.subscribe();
    let task = TaskId::new();
    let employee = EmployeeId::new();
    let d = delivered(
        f.svc
            .notify(
                NewNotification::new(
                    NotificationKind::AgentFailed,
                    Severity::Warning,
                    "Failed: secret project codename",
                )
                .body("token sk-live-123 leaked in the log")
                .entities(EntityRefs {
                    task: Some(task),
                    employee: Some(employee),
                    ..Default::default()
                }),
            )
            .await
            .unwrap(),
    );
    let event = loop {
        let e = events.try_recv().expect("an event was published");
        if e.kind == EventKind::NotificationCreated {
            break e;
        }
    };
    assert_eq!(event.payload["notification_id"], json!(d.notification.id));
    assert_eq!(event.payload["kind"], "agent_failed");
    assert_eq!(event.payload["severity"], "warning");
    assert_eq!(event.payload["task_id"], json!(task));
    assert_eq!(event.payload["employee_id"], json!(employee));
    let everything = format!("{} {}", event.summary, event.payload);
    for secret in ["codename", "sk-live-123", "leaked"] {
        assert!(
            !everything.contains(secret),
            "{secret} leaked: {everything}"
        );
    }
    // A suppressed notification records nothing and announces nothing.
    let mut prefs = f.svc.preferences().await.unwrap();
    prefs.kinds.insert(
        NotificationKind::SystemNotice,
        KindPreference {
            enabled: false,
            min_severity: None,
            toast: false,
        },
    );
    f.svc.set_preferences(&prefs).await.unwrap();
    while events.try_recv().is_ok() {}
    f.svc
        .notify(NewNotification::new(
            NotificationKind::SystemNotice,
            Severity::Info,
            "quiet",
        ))
        .await
        .unwrap();
    assert!(events.try_recv().is_err());
    // The forwarder does not turn its own announcement into another notification.
    assert!(f.svc.notify_event(&event).await.unwrap().is_none());
}
