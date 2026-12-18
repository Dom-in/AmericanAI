//! The org chart and company statistics.

use super::*;

#[tokio::test]
async fn org_chart_reports_span_and_stats() {
    let h = Harness::new().await;
    let c = h.company("Acme", CompanyPolicy::default()).await;
    let dev = h.department(c.id, "Dev").await;
    let qa = h.department(c.id, "QA").await;
    let ceo = h.hire(c.id, "Ceo", RoleKind::Ceo, None, None).await;
    let dev_dir = h
        .hire(
            c.id,
            "Dev Dir",
            RoleKind::Director,
            Some(dev.id),
            Some(ceo.id),
        )
        .await;
    let qa_dir = h
        .hire(
            c.id,
            "QA Dir",
            RoleKind::Director,
            Some(qa.id),
            Some(ceo.id),
        )
        .await;
    let d1 = h
        .hire(
            c.id,
            "Zed",
            RoleKind::Specialist,
            Some(dev.id),
            Some(dev_dir.id),
        )
        .await;
    let d2 = h
        .hire(
            c.id,
            "Amy",
            RoleKind::Specialist,
            Some(dev.id),
            Some(dev_dir.id),
        )
        .await;
    let q1 = h
        .hire(
            c.id,
            "Quinn",
            RoleKind::Specialist,
            Some(qa.id),
            Some(qa_dir.id),
        )
        .await;
    h.org
        .set_department_head(dev.id, Some(dev_dir.id))
        .await
        .unwrap();
    h.org
        .change_status(d1.id, EmploymentStatus::Working)
        .await
        .unwrap();

    let chart = h.org.org_chart(c.id).await.unwrap();
    assert_eq!(chart.company_id, c.id);
    assert_eq!(chart.company_name, "Acme");
    assert_eq!(chart.headcount, 6);
    assert_eq!(chart.roots.len(), 1);
    let root = &chart.roots[0];
    assert_eq!((root.employee.id, root.span), (ceo.id, 5));
    assert_eq!(
        root.reports
            .iter()
            .map(|n| n.employee.id)
            .collect::<Vec<_>>(),
        vec![dev_dir.id, qa_dir.id]
    );
    let dev_node = &root.reports[0];
    assert_eq!(dev_node.employee.department_name.as_deref(), Some("Dev"));
    assert_eq!(dev_node.span, 2);
    // Siblings of equal rank are ordered by name.
    assert_eq!(
        dev_node
            .reports
            .iter()
            .map(|n| n.employee.id)
            .collect::<Vec<_>>(),
        vec![d2.id, d1.id]
    );
    assert_eq!(
        dev_node.reports[1].employee.status,
        EmploymentStatus::Working
    );
    assert_eq!(root.flatten().len(), 6);
    let dev_summary = chart.departments.iter().find(|d| d.id == dev.id).unwrap();
    assert_eq!(
        (dev_summary.headcount, dev_summary.head_id),
        (3, Some(dev_dir.id))
    );
    // The chart serialises to plain JSON for the UI.
    let json = serde_json::to_value(&chart).unwrap();
    assert_eq!(
        json["roots"][0]["reports"][0]["employee"]["title"],
        "Dev Dir"
    );

    assert_eq!(
        ids(&h.org.direct_reports(ceo.id).await.unwrap()),
        vec![dev_dir.id, qa_dir.id]
    );
    assert_eq!(ids(&h.org.direct_reports(q1.id).await.unwrap()), vec![]);
    assert_eq!(
        ids(&h.org.span(ceo.id).await.unwrap()),
        vec![dev_dir.id, qa_dir.id, d2.id, d1.id, q1.id]
    );
    assert_eq!(ids(&h.org.span(qa_dir.id).await.unwrap()), vec![q1.id]);
    let chain = h.org.chain_of_command(d1.id).await.unwrap();
    assert_eq!(
        chain.iter().map(|e| e.id).collect::<Vec<_>>(),
        vec![dev_dir.id, ceo.id]
    );
    assert!(h.org.chain_of_command(ceo.id).await.unwrap().is_empty());
    assert!(matches!(
        h.org.span(EmployeeId::new()).await,
        Err(OrgError::EmployeeNotFound(_))
    ));
    assert!(matches!(
        h.org.org_chart(CompanyId::new()).await,
        Err(OrgError::CompanyNotFound(_))
    ));

    h.org.retire_employee(q1.id).await.unwrap();
    let stats = h.org.company_stats(c.id).await.unwrap();
    assert_eq!(stats.headcount, 5);
    assert_eq!(stats.retired, 1);
    assert_eq!(stats.departments, 2);
    assert_eq!(stats.by_status[&EmploymentStatus::Working], 1);
    assert_eq!(stats.by_status[&EmploymentStatus::Available], 4);
    assert_eq!(stats.by_status[&EmploymentStatus::Retired], 1);
    assert_eq!(stats.by_status[&EmploymentStatus::Blocked], 0);
    assert_eq!(stats.by_role[&RoleKind::Ceo], 1);
    assert_eq!(stats.by_role[&RoleKind::Director], 2);
    assert_eq!(stats.by_role[&RoleKind::Specialist], 2);
    let by_dept: Vec<(Option<DepartmentId>, usize)> = stats
        .by_department
        .iter()
        .map(|d| (d.department_id, d.headcount))
        .collect();
    assert_eq!(
        by_dept,
        vec![(Some(dev.id), 3), (Some(qa.id), 1), (None, 1)]
    );
    assert_eq!(stats.open_positions, 45);
    assert_eq!(
        serde_json::to_value(&stats).unwrap()["by_status"]["on_break"],
        0
    );
}
