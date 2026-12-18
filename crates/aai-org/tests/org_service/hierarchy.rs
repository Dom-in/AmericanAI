//! The single CEO, manager changes and department moves.

use super::*;

#[tokio::test]
async fn a_company_has_at_most_one_ceo_and_the_ceo_has_no_manager() {
    let h = Harness::new().await;
    let c = h.company("Acme", CompanyPolicy::default()).await;
    let director = h.hire(c.id, "Dir", RoleKind::Director, None, None).await;
    let with_manager = h
        .org
        .hire_employee(new_employee(
            c.id,
            "Ceo",
            RoleKind::Ceo,
            None,
            Some(director.id),
        ))
        .await;
    assert!(
        matches!(&with_manager, Err(OrgError::Invalid(m)) if m.contains("CEO has no manager")),
        "{with_manager:?}"
    );

    let ceo = h.hire(c.id, "Ceo", RoleKind::Ceo, None, None).await;
    let second = h
        .org
        .hire_employee(new_employee(c.id, "Usurper", RoleKind::Ceo, None, None))
        .await;
    assert!(
        matches!(&second, Err(OrgError::Conflict(m)) if m.contains("already has a CEO")),
        "{second:?}"
    );
    assert!(matches!(
        h.org.change_manager(ceo.id, Some(director.id)).await,
        Err(OrgError::Invalid(m)) if m.contains("CEO has no manager")
    ));

    // Another company can of course have its own CEO.
    let other = h.company("Other", CompanyPolicy::default()).await;
    h.hire(other.id, "Ceo", RoleKind::Ceo, None, None).await;

    // Once the CEO retires the seat is free again.
    h.org.retire_employee(ceo.id).await.unwrap();
    let successor = h.hire(c.id, "Successor", RoleKind::Ceo, None, None).await;
    assert_eq!(successor.role_kind, RoleKind::Ceo);
}

#[tokio::test]
async fn the_database_itself_refuses_a_second_active_ceo() {
    let h = Harness::new().await;
    let c = h.company("Acme", CompanyPolicy::default()).await;
    let ceo = h.hire(c.id, "Ceo", RoleKind::Ceo, None, None).await;
    // Bypass the service rules entirely: the unique index from migration 0002 still holds.
    let mut clone = ceo.clone();
    clone.id = EmployeeId::new();
    let mut conn = h.db.pool().acquire().await.unwrap();
    assert!(EmployeeRepo::insert(&mut conn, &clone).await.is_err());
    clone.status = EmploymentStatus::Retired;
    EmployeeRepo::insert(&mut conn, &clone)
        .await
        .expect("a retired former CEO does not count");
}

#[tokio::test]
async fn manager_changes_reject_cycles_and_foreign_managers() {
    let mut h = Harness::new().await;
    let c = h.company("Acme", CompanyPolicy::default()).await;
    let other = h.company("Other", CompanyPolicy::default()).await;
    let ceo = h.hire(c.id, "Ceo", RoleKind::Ceo, None, None).await;
    let a = h
        .hire(c.id, "A", RoleKind::Director, None, Some(ceo.id))
        .await;
    let b = h
        .hire(c.id, "B", RoleKind::Director, None, Some(a.id))
        .await;
    let m = h.hire(c.id, "M", RoleKind::Manager, None, Some(b.id)).await;
    let s = h
        .hire(c.id, "S", RoleKind::Specialist, None, Some(m.id))
        .await;
    let outsider = h
        .hire(other.id, "Out", RoleKind::Director, None, None)
        .await;
    h.drain_events();

    // Self-management, a direct loop and a long loop are all rejected.
    for (employee, manager) in [(a.id, a.id), (a.id, b.id), (b.id, m.id)] {
        let r = h.org.change_manager(employee, Some(manager)).await;
        assert!(
            matches!(&r, Err(OrgError::HierarchyCycle { employee: e, manager: mgr, .. }) if *e == employee && *mgr == manager),
            "{r:?}"
        );
        let message = r.as_ref().unwrap_err().to_string();
        assert!(
            !message.contains(&employee.to_string()) && !message.contains(&manager.to_string()),
            "the message names people, not ids: {message}"
        );
        assert_eq!(CoreError::from(r.unwrap_err()).code(), "invalid");
    }
    assert_eq!(
        h.org
            .change_manager(a.id, Some(m.id))
            .await
            .unwrap_err()
            .to_string(),
        "M cannot manage A: it would create a cycle in the chain of command"
    );
    assert!(h.drain_events().is_empty());
    assert_eq!(
        h.org.get_employee(a.id).await.unwrap().manager_id,
        Some(ceo.id),
        "nothing changed"
    );

    let foreign = h.org.change_manager(s.id, Some(outsider.id)).await;
    assert!(
        matches!(&foreign, Err(OrgError::Invalid(msg)) if msg.contains("same company")),
        "{foreign:?}"
    );
    let peer = h
        .hire(c.id, "Peer", RoleKind::Specialist, None, Some(a.id))
        .await;
    assert!(
        matches!(
            h.org.change_manager(m.id, Some(peer.id)).await,
            Err(OrgError::Invalid(_))
        ),
        "specialists cannot manage"
    );
    h.drain_events();
    assert!(matches!(
        h.org.change_manager(EmployeeId::new(), None).await,
        Err(OrgError::EmployeeNotFound(_))
    ));

    // A legal move: B now reports straight to the CEO, taking M and S along.
    let moved = h.org.change_manager(b.id, Some(ceo.id)).await.unwrap();
    assert_eq!(moved.manager_id, Some(ceo.id));
    let chain: Vec<EmployeeId> = h
        .org
        .chain_of_command(s.id)
        .await
        .unwrap()
        .iter()
        .map(|e| e.id)
        .collect();
    assert_eq!(chain, vec![m.id, b.id, ceo.id]);
    let events = h.drain_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, EventKind::EmployeeUpdated);
    assert_eq!(events[0].payload["from"], a.id.to_string());
    assert_eq!(events[0].payload["to"], ceo.id.to_string());
    assert!(events[0].summary.contains("B now reports to Ceo"));

    assert!(
        matches!(
            h.org.change_manager(a.id, Some(m.id)).await,
            Err(OrgError::Invalid(_))
        ),
        "no reporting to a junior"
    );
    // Now that B is no longer below A, A may report to B.
    h.org.change_manager(a.id, Some(b.id)).await.unwrap();
    // Detaching is allowed, and setting the same manager again is a silent no-op.
    h.org.change_manager(s.id, None).await.unwrap();
    h.drain_events();
    h.org.change_manager(s.id, None).await.unwrap();
    assert!(h.drain_events().is_empty());
}

#[tokio::test]
async fn moving_departments_respects_limits_and_vacates_headship() {
    let mut h = Harness::new().await;
    let c = h
        .company(
            "Acme",
            CompanyPolicy {
                max_employees_per_department: 1,
                ..Default::default()
            },
        )
        .await;
    let other = h.company("Other", CompanyPolicy::default()).await;
    let dev = h.department(c.id, "Dev").await;
    let qa = h.department(c.id, "QA").await;
    let foreign = h.department(other.id, "Dev").await;
    let director = h
        .hire(c.id, "Dir", RoleKind::Director, Some(dev.id), None)
        .await;
    let tester = h
        .hire(c.id, "Tester", RoleKind::Specialist, Some(qa.id), None)
        .await;
    h.org
        .set_department_head(dev.id, Some(director.id))
        .await
        .unwrap();
    h.drain_events();

    assert!(matches!(
        h.org.move_department(director.id, Some(qa.id)).await,
        Err(OrgError::PolicyLimit(_))
    ));
    assert!(matches!(
        h.org.move_department(director.id, Some(foreign.id)).await,
        Err(OrgError::Invalid(_))
    ));
    assert_eq!(
        h.org.get_department(dev.id).await.unwrap().head_id,
        Some(director.id)
    );

    h.org.move_department(tester.id, None).await.unwrap();
    let moved = h
        .org
        .move_department(director.id, Some(qa.id))
        .await
        .unwrap();
    assert_eq!(moved.department_id, Some(qa.id));
    assert_eq!(
        h.org.get_department(dev.id).await.unwrap().head_id,
        None,
        "a head who leaves stops being head"
    );
    let events = h.drain_events();
    assert_eq!(events.len(), 2);
    assert!(events[1].summary.contains("moved to department \"QA\""));
    assert_eq!(events[1].payload["to"], qa.id.to_string());
}
