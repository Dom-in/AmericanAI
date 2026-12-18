use crate::common::TestClock;
use aai_comms::notification::PREFERENCES_KEY;
use aai_comms::{
    CommsError, EntityRefs, KindPreference, NewNotification, NotificationFilter, NotificationId,
    NotificationKind, NotificationPreferences, NotificationService, NotifyOutcome, QuietHours,
    Severity, SuppressReason,
};
use aai_core::id::{AccountId, EmployeeId, TaskId};
use aai_core::{Event, EventBus, EventKind};
use aai_storage::Db;
use chrono::{NaiveTime, TimeZone, Utc};
use serde_json::json;

struct Fixture {
    db: Db,
    bus: EventBus,
    clock: TestClock,
    svc: NotificationService,
}

async fn fixture() -> Fixture {
    let db = Db::open_in_memory().await.unwrap();
    let bus = EventBus::new(64);
    let clock = TestClock::new();
    let svc = NotificationService::with_clock(db.clone(), bus.clone(), clock.as_clock());
    Fixture {
        db,
        bus,
        clock,
        svc,
    }
}

fn delivered(outcome: NotifyOutcome) -> aai_comms::Delivery {
    match outcome {
        NotifyOutcome::Delivered(d) => d,
        NotifyOutcome::Suppressed(reason) => {
            panic!("expected delivery, got suppression: {reason:?}")
        }
    }
}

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

#[tokio::test]
async fn preferences_persist_and_gate_delivery() {
    let f = fixture().await;
    assert_eq!(
        f.svc.preferences().await.unwrap(),
        NotificationPreferences::default()
    );

    let mut prefs = NotificationPreferences {
        min_severity: Severity::Success,
        ..Default::default()
    };
    prefs.kinds.insert(
        NotificationKind::AgentResumed,
        KindPreference {
            enabled: false,
            min_severity: None,
            toast: false,
        },
    );
    prefs.kinds.insert(
        NotificationKind::AgentFailed,
        KindPreference {
            enabled: true,
            min_severity: Some(Severity::Critical),
            toast: true,
        },
    );
    prefs.kinds.insert(
        NotificationKind::TaskCompleted,
        KindPreference {
            enabled: true,
            min_severity: None,
            toast: false,
        },
    );
    let mut events = f.bus.subscribe();
    f.svc.set_preferences(&prefs).await.unwrap();
    let changed = events.recv().await.unwrap();
    assert_eq!(changed.kind, EventKind::SettingsChanged);
    assert_eq!(changed.payload["key"], PREFERENCES_KEY);

    // Persisted in the shared settings store: a new service instance sees them.
    let again = NotificationService::new(f.db.clone(), f.bus.clone());
    assert_eq!(again.preferences().await.unwrap(), prefs);

    let n = |kind, severity| NewNotification::new(kind, severity, "x");
    // Disabled kind.
    let out = f
        .svc
        .notify(n(NotificationKind::AgentResumed, Severity::Critical))
        .await
        .unwrap();
    assert_eq!(out, NotifyOutcome::Suppressed(SuppressReason::KindDisabled));
    // Global minimum severity.
    let out = f
        .svc
        .notify(n(NotificationKind::SystemNotice, Severity::Info))
        .await
        .unwrap();
    assert_eq!(
        out,
        NotifyOutcome::Suppressed(SuppressReason::BelowMinimumSeverity {
            minimum: Severity::Success
        })
    );
    // Per-kind minimum severity.
    let out = f
        .svc
        .notify(n(NotificationKind::AgentFailed, Severity::Warning))
        .await
        .unwrap();
    assert_eq!(
        out,
        NotifyOutcome::Suppressed(SuppressReason::BelowMinimumSeverity {
            minimum: Severity::Critical
        })
    );
    assert!(out.delivered().is_none());
    assert!(
        delivered(
            f.svc
                .notify(n(NotificationKind::AgentFailed, Severity::Critical))
                .await
                .unwrap()
        )
        .toast
    );
    // Recorded without a toast when the kind's toast flag is off.
    assert!(
        !delivered(
            f.svc
                .notify(n(NotificationKind::TaskCompleted, Severity::Success))
                .await
                .unwrap()
        )
        .toast
    );
    // A kind without an explicit entry uses the built-in default.
    prefs.kinds.remove(&NotificationKind::ApprovalNeeded);
    f.svc.set_preferences(&prefs).await.unwrap();
    assert!(
        delivered(
            f.svc
                .notify(n(NotificationKind::ApprovalNeeded, Severity::Warning))
                .await
                .unwrap()
        )
        .toast
    );

    // Suppressed notifications were not stored.
    assert_eq!(
        f.svc
            .list(&NotificationFilter::default())
            .await
            .unwrap()
            .len(),
        3
    );

    let bad = NotificationPreferences {
        quiet_hours: Some(QuietHours {
            start: NaiveTime::MIN,
            end: NaiveTime::MIN,
            utc_offset_minutes: 100_000,
        }),
        ..Default::default()
    };
    assert!(matches!(
        f.svc.set_preferences(&bad).await,
        Err(CommsError::Invalid(_))
    ));
}

#[tokio::test]
async fn quiet_hours_hold_back_toasts_but_not_records() {
    let f = fixture().await;
    let hm = |h, m| NaiveTime::from_hms_opt(h, m, 0).unwrap();
    // 22:00-07:00 for a user at UTC+2.
    let mut prefs = NotificationPreferences {
        quiet_hours: Some(QuietHours {
            start: hm(22, 0),
            end: hm(7, 0),
            utc_offset_minutes: 120,
        }),
        ..Default::default()
    };
    f.svc.set_preferences(&prefs).await.unwrap();
    let blocked = |i: u32| {
        NewNotification::new(
            NotificationKind::AgentBlocked,
            Severity::Warning,
            format!("blocked {i}"),
        )
    };
    let critical = |i: u32| {
        NewNotification::new(
            NotificationKind::CriticalIssue,
            Severity::Critical,
            format!("critical {i}"),
        )
    };

    // 21:30 UTC is 23:30 local: quiet.
    f.clock
        .set(Utc.with_ymd_and_hms(2026, 3, 10, 21, 30, 0).unwrap());
    let quiet = delivered(f.svc.notify(blocked(1)).await.unwrap());
    assert!(!quiet.toast, "no toast during quiet hours");
    assert_eq!(
        f.svc.get(quiet.notification.id).await.unwrap().title,
        "blocked 1",
        "but the notification is recorded"
    );
    assert!(
        delivered(f.svc.notify(critical(1)).await.unwrap()).toast,
        "critical issues break through"
    );

    // 04:59 UTC is 06:59 local: still quiet. 05:00 UTC is 07:00 local: over.
    f.clock
        .set(Utc.with_ymd_and_hms(2026, 3, 11, 4, 59, 0).unwrap());
    assert!(!delivered(f.svc.notify(blocked(2)).await.unwrap()).toast);
    f.clock
        .set(Utc.with_ymd_and_hms(2026, 3, 11, 5, 0, 0).unwrap());
    assert!(delivered(f.svc.notify(blocked(3)).await.unwrap()).toast);

    // The user can make quiet hours absolute.
    prefs.critical_breaks_quiet_hours = false;
    f.svc.set_preferences(&prefs).await.unwrap();
    f.clock
        .set(Utc.with_ymd_and_hms(2026, 3, 11, 22, 0, 0).unwrap());
    assert!(!delivered(f.svc.notify(critical(2)).await.unwrap()).toast);
    assert_eq!(f.svc.unread_count().await.unwrap(), 5);
}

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
