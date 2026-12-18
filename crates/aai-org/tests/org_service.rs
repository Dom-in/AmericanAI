//! Integration tests for `OrgService`: companies, departments, employees, hierarchy.

mod common;

use aai_core::id::{CompanyId, DepartmentId, EmployeeId};
use aai_core::{CoreError, EventKind, RiskLevel};
use aai_org::repo::EmployeeRepo;
use aai_org::{
    CompanyPatch, CompanyPolicy, EmployeePatch, EmploymentStatus, NewCompany, NewDepartment,
    OrgError, OrgService, RoleKind, tools,
};
use common::{Harness, ids, new_employee, profile};

// ---------------------------------------------------------------- companies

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

// -------------------------------------------------------------- departments

#[tokio::test]
async fn department_create_rename_and_uniqueness() {
    let mut h = Harness::new().await;
    let c = h.company("Acme", CompanyPolicy::default()).await;
    let other = h.company("Other", CompanyPolicy::default()).await;
    let dev = h.department(c.id, "Development").await;
    let backend = h.sub_department(c.id, dev.id, "Backend").await;
    assert_eq!(backend.parent_id, Some(dev.id));
    assert_eq!(
        ids_of(&h.org.list_departments(c.id).await.unwrap()),
        vec![dev.id, backend.id]
    );
    h.drain_events();

    // Names are unique per company, ignoring case - but free in another company.
    let dup = h
        .org
        .create_department(NewDepartment::new(c.id, "development"))
        .await;
    assert!(matches!(dup, Err(OrgError::Conflict(_))));
    h.department(other.id, "Development").await;

    assert!(matches!(
        h.org.create_department(NewDepartment::new(c.id, " ")).await,
        Err(OrgError::Invalid(_))
    ));
    let no_company = h
        .org
        .create_department(NewDepartment::new(CompanyId::new(), "X"))
        .await;
    assert!(matches!(no_company, Err(OrgError::CompanyNotFound(_))));
    let foreign_parent = h
        .org
        .create_department(NewDepartment {
            parent_id: Some(dev.id),
            ..NewDepartment::new(other.id, "Sub")
        })
        .await;
    assert!(
        matches!(foreign_parent, Err(OrgError::Invalid(_))),
        "a parent must be in the same company"
    );
    h.drain_events();

    let renamed = h
        .org
        .rename_department(dev.id, " Engineering ")
        .await
        .unwrap();
    assert_eq!(renamed.name, "Engineering");
    assert_eq!(
        h.org.get_department(dev.id).await.unwrap().name,
        "Engineering"
    );
    let events = h.drain_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, EventKind::CompanyUpdated);
    assert_eq!(events[0].payload["department_id"], dev.id.to_string());
    assert!(events[0].summary.contains("Development") && events[0].summary.contains("Engineering"));

    assert!(matches!(
        h.org.rename_department(backend.id, "ENGINEERING").await,
        Err(OrgError::Conflict(_))
    ));
    assert!(matches!(
        h.org.rename_department(DepartmentId::new(), "X").await,
        Err(OrgError::DepartmentNotFound(_))
    ));
    // Renaming to its own name (even with different case) is allowed.
    assert_eq!(
        h.org
            .rename_department(dev.id, "engineering")
            .await
            .unwrap()
            .name,
        "engineering"
    );
}

fn ids_of(list: &[aai_org::Department]) -> Vec<DepartmentId> {
    list.iter().map(|d| d.id).collect()
}

#[tokio::test]
async fn department_head_must_be_an_eligible_employee_of_the_company() {
    let mut h = Harness::new().await;
    let c = h.company("Acme", CompanyPolicy::default()).await;
    let other = h.company("Other", CompanyPolicy::default()).await;
    let dev = h.department(c.id, "Dev").await;
    let director = h
        .hire(c.id, "Dir", RoleKind::Director, Some(dev.id), None)
        .await;
    let specialist = h
        .hire(
            c.id,
            "Spec",
            RoleKind::Specialist,
            Some(dev.id),
            Some(director.id),
        )
        .await;
    let outsider = h
        .hire(other.id, "Out", RoleKind::Director, None, None)
        .await;
    h.drain_events();

    let headed = h
        .org
        .set_department_head(dev.id, Some(director.id))
        .await
        .unwrap();
    assert_eq!(headed.head_id, Some(director.id));
    assert_eq!(
        h.org.get_department(dev.id).await.unwrap().head_id,
        Some(director.id)
    );
    let events = h.drain_events();
    assert_eq!(events[0].kind, EventKind::CompanyUpdated);
    assert_eq!(events[0].payload["head_id"], director.id.to_string());

    let foreign = h.org.set_department_head(dev.id, Some(outsider.id)).await;
    assert!(
        matches!(&foreign, Err(OrgError::Invalid(m)) if m.contains("employee of the company")),
        "{foreign:?}"
    );
    assert!(matches!(
        h.org.set_department_head(dev.id, Some(specialist.id)).await,
        Err(OrgError::Invalid(_))
    ));
    assert!(matches!(
        h.org
            .set_department_head(dev.id, Some(EmployeeId::new()))
            .await,
        Err(OrgError::Invalid(_))
    ));
    assert_eq!(
        h.org.get_department(dev.id).await.unwrap().head_id,
        Some(director.id),
        "failed attempts change nothing"
    );

    assert_eq!(
        h.org
            .set_department_head(dev.id, None)
            .await
            .unwrap()
            .head_id,
        None
    );
    h.org.retire_employee(director.id).await.unwrap();
    assert!(matches!(
        h.org.set_department_head(dev.id, Some(director.id)).await,
        Err(OrgError::Conflict(_))
    ));
}

#[tokio::test]
async fn deleting_a_department_requires_it_to_be_empty_and_tidies_references() {
    let mut h = Harness::new().await;
    let c = h.company("Acme", CompanyPolicy::default()).await;
    let dev = h.department(c.id, "Dev").await;
    let backend = h.sub_department(c.id, dev.id, "Backend").await;
    let storage = h.sub_department(c.id, backend.id, "Storage").await;
    let qa = h.department(c.id, "QA").await;
    let in_backend = h
        .hire(c.id, "B", RoleKind::Specialist, Some(backend.id), None)
        .await;
    let mut helper = new_employee(c.id, "Helper", RoleKind::Specialist, Some(qa.id), None);
    helper.profile.dotted_line_departments = vec![backend.id, dev.id];
    let helper = h.org.hire_employee(helper).await.unwrap();
    h.drain_events();

    let busy = h.org.delete_department(backend.id).await;
    assert!(
        matches!(&busy, Err(OrgError::Conflict(m)) if m.contains("1 employee")),
        "{busy:?}"
    );

    h.org
        .move_department(in_backend.id, Some(dev.id))
        .await
        .unwrap();
    h.drain_events();
    h.org.delete_department(backend.id).await.unwrap();
    assert_eq!(h.drain_kinds(), vec![EventKind::DepartmentDeleted]);
    assert!(matches!(
        h.org.get_department(backend.id).await,
        Err(OrgError::DepartmentNotFound(_))
    ));
    assert_eq!(
        h.org.get_department(storage.id).await.unwrap().parent_id,
        Some(dev.id),
        "children move up"
    );
    assert_eq!(
        h.org
            .get_employee(helper.id)
            .await
            .unwrap()
            .profile
            .dotted_line_departments,
        vec![dev.id]
    );

    // A department holding only retired employees can be deleted; they become unassigned.
    h.org.retire_employee(in_backend.id).await.unwrap();
    h.org.delete_department(storage.id).await.unwrap();
    h.org.delete_department(dev.id).await.unwrap();
    assert_eq!(
        h.org
            .get_employee(in_backend.id)
            .await
            .unwrap()
            .department_id,
        None
    );
}

// ------------------------------------------------------------------ hiring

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

// --------------------------------------------------------------- hierarchy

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

// ------------------------------------------------------------------ status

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

// -------------------------------------------------------------- retirement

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

// ----------------------------------------------------------------- updates

#[tokio::test]
async fn employee_details_and_profile_updates() {
    let mut h = Harness::new().await;
    let c = h.company("Acme", CompanyPolicy::default()).await;
    let other = h.company("Other", CompanyPolicy::default()).await;
    let foreign_dept = h.department(other.id, "Dev").await;
    let mut input = new_employee(c.id, "Ada", RoleKind::Specialist, None, None);
    input.profile = profile(&[("Rust", 3)], &[tools::GIT, tools::DEPLOY, tools::FS_READ]);
    let e = h.org.hire_employee(input).await.unwrap();
    h.drain_events();

    let patch = EmployeePatch {
        title: Some(" Senior Developer ".into()),
        description: Some("Leads".into()),
        name: None,
    };
    let updated = h.org.update_employee(e.id, patch).await.unwrap();
    assert_eq!(
        (updated.name.as_str(), updated.title.as_str()),
        ("Ada", "Senior Developer")
    );
    assert!(updated.updated_at >= e.updated_at);
    assert_eq!(h.drain_kinds(), vec![EventKind::EmployeeUpdated]);
    let blank = EmployeePatch {
        name: Some("".into()),
        ..Default::default()
    };
    assert!(matches!(
        h.org.update_employee(e.id, blank).await,
        Err(OrgError::Invalid(_))
    ));
    h.org
        .update_employee(e.id, EmployeePatch::default())
        .await
        .unwrap();
    assert!(h.drain_events().is_empty(), "an empty patch is a no-op");

    let mut next = updated.profile.clone();
    next.skills.push(aai_org::Skill::new("SQL", 4));
    next.decision_authority = RiskLevel::Medium;
    let with_profile = h.org.update_profile(e.id, next.clone()).await.unwrap();
    assert_eq!(with_profile.profile.skills.len(), 2);
    assert_eq!(
        h.org.get_employee(e.id).await.unwrap().profile,
        with_profile.profile
    );
    assert_eq!(
        with_profile.profile.avatar, e.profile.avatar,
        "the avatar is kept"
    );
    assert_eq!(h.drain_kinds(), vec![EventKind::EmployeeUpdated]);

    let mut illegal = next.clone();
    illegal.tool_permissions.push("launch.missiles".into());
    let r = h.org.update_profile(e.id, illegal).await;
    assert!(
        matches!(&r, Err(OrgError::PermissionDenied(m)) if m.contains("launch.missiles")),
        "{r:?}"
    );
    let mut wrong_dept = next.clone();
    wrong_dept.dotted_line_departments = vec![foreign_dept.id];
    assert!(matches!(
        h.org.update_profile(e.id, wrong_dept).await,
        Err(OrgError::Invalid(_))
    ));
    let mut bad_tier = next;
    bad_tier.model_policy.preferred_tier = 0;
    assert!(matches!(
        h.org.update_profile(e.id, bad_tier).await,
        Err(OrgError::Invalid(_))
    ));
    assert_eq!(
        h.org.get_employee(e.id).await.unwrap().profile,
        with_profile.profile
    );

    // Narrowing company policy takes tools away immediately, without rewriting profiles.
    let all = h.org.effective_tools(e.id).await.unwrap();
    assert_eq!(
        all,
        vec![
            tools::DEPLOY.to_string(),
            tools::FS_READ.to_string(),
            tools::GIT.to_string()
        ]
    );
    let narrow = CompanyPolicy {
        allowed_tools: vec![tools::GIT.into(), tools::FS_READ.into()],
        ..Default::default()
    };
    h.org
        .update_company(
            c.id,
            CompanyPatch {
                policy: Some(narrow),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        h.org.effective_tools(e.id).await.unwrap(),
        vec![tools::FS_READ.to_string(), tools::GIT.to_string()]
    );
    h.org
        .change_status(e.id, EmploymentStatus::Suspended)
        .await
        .unwrap();
    assert!(
        h.org.effective_tools(e.id).await.unwrap().is_empty(),
        "suspended employees may use nothing"
    );
}

// ------------------------------------------------------------- concurrency

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_hires_never_exceed_the_limit() {
    // A file-backed database has a real multi-connection pool, unlike the in-memory one.
    let dir = tempfile::tempdir().unwrap();
    let db = aai_storage::Db::open(&dir.path().join("org.db"))
        .await
        .unwrap();
    let org = OrgService::new(db.clone(), aai_core::EventBus::new(64));
    let c = org
        .create_company(NewCompany {
            policy: CompanyPolicy {
                max_employees: 5,
                ..Default::default()
            },
            ..NewCompany::named("Acme")
        })
        .await
        .unwrap();

    let mut tasks = Vec::new();
    for i in 0..16 {
        let org = org.clone();
        let role = if i % 2 == 0 {
            RoleKind::Ceo
        } else {
            RoleKind::Specialist
        };
        tasks.push(tokio::spawn(async move {
            org.hire_employee(new_employee(c.id, &format!("E{i}"), role, None, None))
                .await
        }));
    }
    let mut hired = 0;
    for t in tasks {
        match t.await.unwrap() {
            Ok(_) => hired += 1,
            Err(OrgError::PolicyLimit(_) | OrgError::Conflict(_)) => {}
            Err(other) => panic!("unexpected error under contention: {other}"),
        }
    }
    assert_eq!(hired, 5);
    let staff = org.list_employees(c.id, true).await.unwrap();
    assert_eq!(staff.len(), 5);
    assert!(
        staff
            .iter()
            .filter(|e| e.role_kind == RoleKind::Ceo)
            .count()
            <= 1
    );
    db.close().await;
}
