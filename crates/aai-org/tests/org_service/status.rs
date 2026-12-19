//! Employment status transitions and the working limit.

use super::*;

async fn status_of(org: &OrgService, id: EmployeeId) -> EmploymentStatus {
    org.get_employee(id).await.unwrap().status
}

#[tokio::test]
async fn status_changes_follow_the_transition_table() {
    use EmploymentStatus::*;
    let mut h = Harness::new().await;
    let c = h.company("Acme", CompanyPolicy::default()).await;
    let e = h.hire(c.id, "Ada", RoleKind::Specialist, None, None).await;
    h.drain_events();
    assert_eq!(e.last_active_at, None);

    // A normal working day.
    for to in [
        Planning, Working, Waiting, Working, Reviewing, Blocked, Available, OnBreak, Offline,
        Available,
    ] {
        let updated = h
            .org
            .change_status(e.id, to)
            .await
            .unwrap_or_else(|err| panic!("-> {to}: {err}"));
        assert_eq!(updated.status, to);
        assert_eq!(status_of(&h.org, e.id).await, to);
    }
    let events = h.drain_events();
    assert_eq!(events.len(), 10);
    assert!(
        events
            .iter()
            .all(|ev| ev.kind == EventKind::EmployeeStatusChanged)
    );
    assert_eq!(
        (
            events[0].payload["from"].as_str(),
            events[0].payload["to"].as_str()
        ),
        (Some("available"), Some("planning"))
    );
    assert!(events[0].summary.contains("Ada is now planning"));
    assert!(
        h.org
            .get_employee(e.id)
            .await
            .unwrap()
            .last_active_at
            .is_some(),
        "engaged statuses record activity"
    );

    // Setting the current status again is a silent no-op.
    h.org.change_status(e.id, Available).await.unwrap();
    assert!(h.drain_events().is_empty());

    // From a break you cannot jump straight into work.
    h.org.change_status(e.id, OnBreak).await.unwrap();
    let r = h.org.change_status(e.id, Working).await;
    assert!(
        matches!(
            &r,
            Err(OrgError::InvalidTransition {
                from: OnBreak,
                to: Working,
                ..
            })
        ),
        "{r:?}"
    );
    assert_eq!(CoreError::from(r.unwrap_err()).code(), "conflict");
    assert_eq!(status_of(&h.org, e.id).await, OnBreak);

    // Suspension can only be left through reinstatement.
    h.org.change_status(e.id, Suspended).await.unwrap();
    for to in [Available, Working, Offline, OnBreak] {
        let r = h.org.change_status(e.id, to).await;
        assert!(
            matches!(&r, Err(OrgError::InvalidTransition { from: Suspended, reason, .. }) if reason.contains("reinstated")),
            "{r:?}"
        );
    }
    h.drain_events();
    let back = h.org.reinstate_employee(e.id).await.unwrap();
    assert_eq!(back.status, Available);
    let events = h.drain_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, EventKind::EmployeeStatusChanged);
    assert_eq!(events[0].payload["reinstated"], true);
    assert!(matches!(
        h.org.reinstate_employee(e.id).await,
        Err(OrgError::InvalidTransition {
            from: Available,
            ..
        })
    ));

    // Retirement is not an ordinary status change...
    let r = h.org.change_status(e.id, Retired).await;
    assert!(
        matches!(&r, Err(OrgError::InvalidTransition { to: Retired, reason, .. }) if reason.contains("retire")),
        "{r:?}"
    );
    // ...and once retired, nothing moves any more.
    h.org.retire_employee(e.id).await.unwrap();
    for to in [Available, Working, Suspended, Offline] {
        let r = h.org.change_status(e.id, to).await;
        assert!(
            matches!(&r, Err(OrgError::InvalidTransition { from: Retired, .. })),
            "{r:?}"
        );
    }
    assert!(matches!(
        h.org.reinstate_employee(e.id).await,
        Err(OrgError::InvalidTransition { from: Retired, .. })
    ));
    assert!(matches!(
        h.org.change_status(EmployeeId::new(), Working).await,
        Err(OrgError::EmployeeNotFound(_))
    ));
}

#[tokio::test]
async fn concurrent_working_limit_is_enforced() {
    use EmploymentStatus::*;
    let h = Harness::new().await;
    let c = h
        .company(
            "Acme",
            CompanyPolicy {
                max_concurrent_working: 2,
                ..Default::default()
            },
        )
        .await;
    let a = h.hire(c.id, "A", RoleKind::Specialist, None, None).await;
    let b = h.hire(c.id, "B", RoleKind::Specialist, None, None).await;
    let d = h.hire(c.id, "D", RoleKind::Specialist, None, None).await;
    h.org.change_status(a.id, Working).await.unwrap();
    h.org.change_status(b.id, Working).await.unwrap();
    let r = h.org.change_status(d.id, Working).await;
    assert!(
        matches!(&r, Err(OrgError::PolicyLimit(m)) if m.contains("maximum of 2")),
        "{r:?}"
    );
    // Other engaged statuses are not capped, and a freed slot can be taken.
    h.org.change_status(d.id, Planning).await.unwrap();
    h.org.change_status(a.id, Reviewing).await.unwrap();
    h.org.change_status(d.id, Working).await.unwrap();
}
