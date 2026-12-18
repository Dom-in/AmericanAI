//! Hiring: profiles, policy limits and reference checks.

use super::*;

#[tokio::test]
async fn hiring_persists_the_full_profile_and_emits_an_event() {
    let mut h = Harness::new().await;
    let c = h.company("Acme", CompanyPolicy::default()).await;
    let dev = h.department(c.id, "Dev").await;
    let qa = h.department(c.id, "QA").await;
    let ceo = h
        .hire(c.id, "Grace Hopper", RoleKind::Ceo, None, None)
        .await;
    h.drain_events();

    let mut input = new_employee(
        c.id,
        "Ada Lovelace",
        RoleKind::Specialist,
        Some(dev.id),
        Some(ceo.id),
    );
    input.title = "Rust Developer".into();
    input.description = "Writes Rust".into();
    input.profile = profile(&[("Rust", 5), ("SQL", 3)], &[tools::GIT, tools::FS_READ]);
    input.profile.personality.communication_style = "Terse".into();
    input.profile.personality.traits = vec!["careful".into()];
    input.profile.responsibilities = vec!["Ship code".into()];
    input.profile.model_policy.preferred_tier = 4;
    input.profile.model_policy.requires_vision = true;
    input.profile.model_policy.preferred_models = vec!["some-model".into()];
    input.profile.model_policy.max_cost_per_task_usd = Some(1.5);
    input.profile.model_policy.allow_local_only = true;
    input.profile.decision_authority = RiskLevel::Medium;
    input.profile.dotted_line_departments = vec![qa.id];
    let hired = h.org.hire_employee(input).await.unwrap();

    assert_eq!(hired.status, EmploymentStatus::Available);
    assert_eq!(hired.manager_id, Some(ceo.id));
    assert!(hired.profile.avatar.starts_with("AL:"));
    assert_eq!(
        hired.profile.tool_permissions,
        vec![tools::FS_READ.to_string(), tools::GIT.to_string()]
    );
    let stored = h.org.get_employee(hired.id).await.unwrap();
    assert_eq!(
        stored, hired,
        "everything survives the round trip through SQLite"
    );
    assert_eq!(stored.profile.dotted_line_departments, vec![qa.id]);
    assert_eq!(stored.profile.decision_authority, RiskLevel::Medium);

    let events = h.drain_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, EventKind::EmployeeHired);
    assert!(
        events[0].summary.contains("Ada Lovelace") && events[0].summary.contains("Rust Developer")
    );
    assert!(events[0].summary.contains("Dev"));
    assert_eq!(events[0].payload["employee_id"], hired.id.to_string());
    assert_eq!(events[0].payload["company_id"], c.id.to_string());
    assert_eq!(events[0].payload["manager_id"], ceo.id.to_string());
    assert_eq!(events[0].payload["role_kind"], "specialist");
}

#[tokio::test]
async fn hiring_enforces_company_policy_limits() {
    let mut h = Harness::new().await;
    let policy = CompanyPolicy {
        max_employees: 3,
        max_employees_per_department: 2,
        ..Default::default()
    };
    let c = h.company("Acme", policy).await;
    let dev = h.department(c.id, "Dev").await;
    let qa = h.department(c.id, "QA").await;
    let a = h
        .hire(c.id, "A", RoleKind::Specialist, Some(dev.id), None)
        .await;
    h.hire(c.id, "B", RoleKind::Specialist, Some(dev.id), None)
        .await;
    h.drain_events();

    let full_dept = h
        .org
        .hire_employee(new_employee(
            c.id,
            "C",
            RoleKind::Specialist,
            Some(dev.id),
            None,
        ))
        .await;
    assert!(
        matches!(&full_dept, Err(OrgError::PolicyLimit(m)) if m.contains("Dev") && m.contains('2')),
        "{full_dept:?}"
    );
    assert!(h.drain_events().is_empty(), "a rejected hire emits nothing");

    h.hire(c.id, "C", RoleKind::Specialist, Some(qa.id), None)
        .await;
    let full_company = h
        .org
        .hire_employee(new_employee(
            c.id,
            "D",
            RoleKind::Specialist,
            Some(qa.id),
            None,
        ))
        .await;
    assert!(
        matches!(&full_company, Err(OrgError::PolicyLimit(m)) if m.contains("maximum of 3")),
        "{full_company:?}"
    );
    assert_eq!(
        CoreError::from(full_company.unwrap_err()).code(),
        "conflict"
    );
    assert_eq!(h.org.list_employees(c.id, true).await.unwrap().len(), 3);

    // Retiring frees a seat, both in the company and in the department.
    h.org.retire_employee(a.id).await.unwrap();
    h.hire(c.id, "D", RoleKind::Specialist, Some(dev.id), None)
        .await;

    // Raising the limit in the policy takes effect immediately.
    let raised = CompanyPolicy {
        max_employees: 4,
        max_employees_per_department: 2,
        ..Default::default()
    };
    h.org
        .update_company(
            c.id,
            CompanyPatch {
                policy: Some(raised),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    h.hire(c.id, "E", RoleKind::Specialist, None, None).await;
}

#[tokio::test]
async fn hiring_validates_references_and_tools() {
    let h = Harness::new().await;
    let c = h
        .company(
            "Acme",
            CompanyPolicy {
                allowed_tools: vec![tools::GIT.into()],
                ..Default::default()
            },
        )
        .await;
    let other = h.company("Other", CompanyPolicy::default()).await;
    let foreign_dept = h.department(other.id, "Dev").await;
    let foreign_boss = h.hire(other.id, "Boss", RoleKind::Ceo, None, None).await;

    let no_company = h
        .org
        .hire_employee(new_employee(
            CompanyId::new(),
            "A",
            RoleKind::Specialist,
            None,
            None,
        ))
        .await;
    assert!(matches!(no_company, Err(OrgError::CompanyNotFound(_))));
    let wrong_dept = h
        .org
        .hire_employee(new_employee(
            c.id,
            "A",
            RoleKind::Specialist,
            Some(foreign_dept.id),
            None,
        ))
        .await;
    assert!(matches!(wrong_dept, Err(OrgError::Invalid(_))));
    let wrong_manager = h
        .org
        .hire_employee(new_employee(
            c.id,
            "A",
            RoleKind::Specialist,
            None,
            Some(foreign_boss.id),
        ))
        .await;
    assert!(
        matches!(&wrong_manager, Err(OrgError::Invalid(m)) if m.contains("same company")),
        "{wrong_manager:?}"
    );

    let mut greedy = new_employee(c.id, "A", RoleKind::Specialist, None, None);
    greedy.profile = profile(&[], &[tools::GIT, tools::DEPLOY]);
    let denied = h.org.hire_employee(greedy).await;
    assert!(
        matches!(&denied, Err(OrgError::PermissionDenied(m)) if m.contains(tools::DEPLOY)),
        "{denied:?}"
    );

    let mut bad_skill = new_employee(c.id, "A", RoleKind::Specialist, None, None);
    bad_skill.profile = profile(&[("Rust", 9)], &[]);
    assert!(matches!(
        h.org.hire_employee(bad_skill).await,
        Err(OrgError::Invalid(_))
    ));
    assert!(h.org.list_employees(c.id, true).await.unwrap().is_empty());
}
