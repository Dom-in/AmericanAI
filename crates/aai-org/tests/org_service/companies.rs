//! Company lifecycle, validation and deletion.

use super::*;

#[tokio::test]
async fn company_lifecycle_with_events() {
    let mut h = Harness::new().await;
    let created = h
        .org
        .create_company(NewCompany {
            description: " Makes things ".into(),
            mission: "Ship".into(),
            monthly_budget_usd: Some(250.0),
            ..NewCompany::named("  Acme  ")
        })
        .await
        .unwrap();
    assert_eq!(created.name, "Acme");
    assert_eq!(created.description, "Makes things");
    assert_eq!(created.policy, CompanyPolicy::default());
    assert_eq!(h.org.get_company(created.id).await.unwrap(), created);
    assert_eq!(h.org.list_companies().await.unwrap(), vec![created.clone()]);

    let events = h.drain_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, EventKind::CompanyCreated);
    assert!(events[0].summary.contains("Acme"));
    assert_eq!(events[0].payload["company_id"], created.id.to_string());

    let policy = CompanyPolicy {
        max_employees: 3,
        allowed_tools: vec!["git".into(), "git".into()],
        ..Default::default()
    };
    let updated = h
        .org
        .update_company(
            created.id,
            CompanyPatch {
                name: Some("Acme Labs".into()),
                monthly_budget_usd: Some(None),
                policy: Some(policy),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(updated.name, "Acme Labs");
    assert_eq!(updated.monthly_budget_usd, None);
    assert_eq!(updated.policy.max_employees, 3);
    assert_eq!(updated.policy.allowed_tools, vec!["git".to_string()]);
    assert_eq!(
        updated.mission, "Ship",
        "untouched fields stay as they were"
    );
    assert!(updated.updated_at >= created.updated_at);
    assert_eq!(h.org.get_company(created.id).await.unwrap(), updated);
    let events = h.drain_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, EventKind::CompanyUpdated);
    assert_eq!(
        events[0].payload["changed"],
        serde_json::json!(["name", "monthly_budget_usd", "policy"])
    );

    // A patch that changes nothing writes nothing and emits nothing.
    let same = h.org.update_company(
        created.id,
        CompanyPatch {
            name: Some("Acme Labs".into()),
            ..Default::default()
        },
    );
    assert_eq!(same.await.unwrap(), updated);
    assert!(h.drain_events().is_empty());

    h.org.delete_company(created.id).await.unwrap();
    assert_eq!(h.drain_kinds(), vec![EventKind::CompanyDeleted]);
    assert!(
        matches!(h.org.get_company(created.id).await, Err(OrgError::CompanyNotFound(id)) if id == created.id)
    );
    assert!(matches!(
        h.org.delete_company(created.id).await,
        Err(OrgError::CompanyNotFound(_))
    ));
    assert!(h.org.list_companies().await.unwrap().is_empty());
}

#[tokio::test]
async fn company_input_is_validated() {
    let h = Harness::new().await;
    assert!(matches!(
        h.org.create_company(NewCompany::named("  ")).await,
        Err(OrgError::Invalid(_))
    ));
    let negative = NewCompany {
        monthly_budget_usd: Some(-1.0),
        ..NewCompany::named("A")
    };
    assert!(matches!(
        h.org.create_company(negative).await,
        Err(OrgError::Invalid(_))
    ));
    let zero = NewCompany {
        policy: CompanyPolicy {
            max_employees: 0,
            ..Default::default()
        },
        ..NewCompany::named("A")
    };
    assert!(matches!(
        h.org.create_company(zero).await,
        Err(OrgError::Invalid(_))
    ));

    let c = h.company("A", CompanyPolicy::default()).await;
    let blank = CompanyPatch {
        name: Some(" ".into()),
        ..Default::default()
    };
    assert!(matches!(
        h.org.update_company(c.id, blank).await,
        Err(OrgError::Invalid(_))
    ));
    let missing = h
        .org
        .update_company(CompanyId::new(), CompanyPatch::default())
        .await;
    assert!(matches!(missing, Err(OrgError::CompanyNotFound(_))));
}

#[tokio::test]
async fn deleting_a_company_removes_its_departments_and_employees() {
    let h = Harness::new().await;
    let a = h.company("A", CompanyPolicy::default()).await;
    let b = h.company("B", CompanyPolicy::default()).await;
    let dept = h.department(a.id, "Dev").await;
    let ceo = h.hire(a.id, "Ceo", RoleKind::Ceo, None, None).await;
    let dev = h
        .hire(
            a.id,
            "Dev",
            RoleKind::Specialist,
            Some(dept.id),
            Some(ceo.id),
        )
        .await;
    let other = h.hire(b.id, "Other", RoleKind::Ceo, None, None).await;

    h.org.delete_company(a.id).await.unwrap();
    assert!(matches!(
        h.org.get_department(dept.id).await,
        Err(OrgError::DepartmentNotFound(_))
    ));
    assert!(matches!(
        h.org.get_employee(dev.id).await,
        Err(OrgError::EmployeeNotFound(_))
    ));
    assert!(matches!(
        h.org.get_employee(ceo.id).await,
        Err(OrgError::EmployeeNotFound(_))
    ));
    assert_eq!(
        h.org.get_employee(other.id).await.unwrap().id,
        other.id,
        "other companies are untouched"
    );
}
