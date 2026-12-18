//! Preferences and quiet hours.

use super::*;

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
