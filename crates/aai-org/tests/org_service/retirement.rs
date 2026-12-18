//! Retiring employees.

use super::*;

#[tokio::test]
async fn retiring_reassigns_reports_and_keeps_the_record() {
    let mut h = Harness::new().await;
    let c = h.company("Acme", CompanyPolicy::default()).await;
    let dev = h.department(c.id, "Dev").await;
    let ceo = h.hire(c.id, "Ceo", RoleKind::Ceo, None, None).await;
    let director = h
        .hire(c.id, "Dir", RoleKind::Director, Some(dev.id), Some(ceo.id))
        .await;
    let s1 = h
        .hire(
            c.id,
            "S1",
            RoleKind::Specialist,
            Some(dev.id),
            Some(director.id),
        )
        .await;
    let s2 = h
        .hire(
            c.id,
            "S2",
            RoleKind::Specialist,
            Some(dev.id),
            Some(director.id),
        )
        .await;
    let old = h
        .hire(
            c.id,
            "Old",
            RoleKind::Specialist,
            Some(dev.id),
            Some(director.id),
        )
        .await;
    h.org
        .set_department_head(dev.id, Some(director.id))
        .await
        .unwrap();
    h.org.retire_employee(old.id).await.unwrap();
    h.org
        .change_status(director.id, EmploymentStatus::Working)
        .await
        .unwrap();
    h.drain_events();

    let retired = h.org.retire_employee(director.id).await.unwrap();
    assert_eq!(retired.status, EmploymentStatus::Retired);

    // Soft: the record is still there, with its history intact.
    let stored = h.org.get_employee(director.id).await.unwrap();
    assert_eq!(stored.status, EmploymentStatus::Retired);
    assert_eq!(stored.manager_id, Some(ceo.id));
    assert_eq!(h.org.list_employees(c.id, true).await.unwrap().len(), 5);
    assert_eq!(
        ids(&h.org.list_employees(c.id, false).await.unwrap()),
        vec![ceo.id, s1.id, s2.id]
    );

    // Reports moved up to the retiree's manager; the department lost its head.
    for id in [s1.id, s2.id] {
        assert_eq!(
            h.org.get_employee(id).await.unwrap().manager_id,
            Some(ceo.id)
        );
    }
    assert_eq!(
        ids(&h.org.direct_reports(ceo.id).await.unwrap()),
        vec![s1.id, s2.id]
    );
    assert_eq!(
        h.org.get_employee(old.id).await.unwrap().manager_id,
        Some(director.id),
        "already-retired reports are left alone"
    );
    assert_eq!(h.org.get_department(dev.id).await.unwrap().head_id, None);
    let chart = h.org.org_chart(c.id).await.unwrap();
    assert_eq!(
        (chart.headcount, chart.roots.len(), chart.roots[0].span),
        (3, 1, 2)
    );

    let events = h.drain_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, EventKind::EmployeeRetired);
    assert!(
        events[0].summary.contains("Dir")
            && events[0].summary.contains("2 report(s) now report to Ceo")
    );
    assert_eq!(events[0].payload["employee_id"], director.id.to_string());
    assert_eq!(events[0].payload["new_manager_id"], ceo.id.to_string());
    assert_eq!(
        events[0].payload["reassigned_reports"],
        serde_json::json!([s1.id, s2.id])
    );
    assert_eq!(
        events[0].payload["vacated_departments"],
        serde_json::json!([dev.id])
    );
    assert_eq!(events[0].payload["previous_status"], "working");

    // Retired is terminal and the record is frozen.
    assert!(matches!(
        h.org.retire_employee(director.id).await,
        Err(OrgError::InvalidTransition { .. })
    ));
    let patch = EmployeePatch {
        title: Some("Ghost".into()),
        ..Default::default()
    };
    assert!(matches!(
        h.org.update_employee(director.id, patch).await,
        Err(OrgError::Conflict(_))
    ));
    assert!(matches!(
        h.org.update_profile(director.id, Default::default()).await,
        Err(OrgError::Conflict(_))
    ));
    assert!(matches!(
        h.org.change_manager(director.id, None).await,
        Err(OrgError::Conflict(_))
    ));
    assert!(matches!(
        h.org.move_department(director.id, None).await,
        Err(OrgError::Conflict(_))
    ));
    assert!(matches!(
        h.org.change_manager(s1.id, Some(director.id)).await,
        Err(OrgError::Conflict(_))
    ));

    // Retiring the top of the tree leaves the reports without a manager.
    h.org.retire_employee(ceo.id).await.unwrap();
    for id in [s1.id, s2.id] {
        assert_eq!(h.org.get_employee(id).await.unwrap().manager_id, None);
    }
    assert_eq!(h.org.org_chart(c.id).await.unwrap().roots.len(), 2);
    // A suspended employee can still be retired.
    h.org
        .change_status(s1.id, EmploymentStatus::Suspended)
        .await
        .unwrap();
    h.org.retire_employee(s1.id).await.unwrap();
}
