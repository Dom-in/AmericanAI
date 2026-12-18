use super::*;
use crate::model::{CompanyPolicy, Skill};
use aai_core::id::CompanyId;

fn ctx(policy: CompanyPolicy) -> CompanyContext {
    let now = crate::now();
    CompanyContext {
        company: Company {
            id: CompanyId::new(),
            name: "Acme".into(),
            description: String::new(),
            mission: String::new(),
            monthly_budget_usd: None,
            policy,
            created_at: now,
            updated_at: now,
        },
        departments: Vec::new(),
        roster: Roster::default(),
    }
}

fn add_department(ctx: &mut CompanyContext, name: &str) -> DepartmentId {
    let now = crate::now();
    let d = Department {
        id: DepartmentId::new(),
        company_id: ctx.company.id,
        parent_id: None,
        name: name.into(),
        description: String::new(),
        head_id: None,
        created_at: now,
        updated_at: now,
    };
    ctx.departments.push(d.clone());
    d.id
}

/// Plans the hire against `ctx` (whatever company the draft named) and records it.
fn hire(ctx: &mut CompanyContext, mut input: NewEmployee) -> OrgResult<Employee> {
    input.company_id = ctx.company.id;
    let e = ctx.plan_hire(input)?;
    ctx.roster.upsert(e.clone());
    Ok(e)
}

/// A hire whose company is filled in by [`hire`].
fn draft(name: &str, role: RoleKind, manager: Option<EmployeeId>) -> NewEmployee {
    NewEmployee {
        manager_id: manager,
        ..NewEmployee::new(CompanyId::new(), name, name, role)
    }
}

fn new(
    ctx: &CompanyContext,
    name: &str,
    role: RoleKind,
    manager: Option<EmployeeId>,
) -> NewEmployee {
    NewEmployee {
        manager_id: manager,
        ..NewEmployee::new(ctx.company.id, name, name, role)
    }
}

#[test]
fn hire_produces_an_available_employee_with_avatar() {
    let mut c = ctx(CompanyPolicy::default());
    let input = NewEmployee {
        profile: EmployeeProfile {
            skills: vec![Skill::new("Strategy", 5)],
            ..Default::default()
        },
        ..new(&c, "  Ada Lovelace ", RoleKind::Ceo, None)
    };
    let e = hire(&mut c, input).unwrap();
    assert_eq!(e.name, "Ada Lovelace");
    assert_eq!(e.status, EmploymentStatus::Available);
    assert!(e.profile.avatar.starts_with("AL:"));
    assert_eq!(e.created_at, e.updated_at);
}

#[test]
fn blank_name_or_title_is_invalid() {
    let c = ctx(CompanyPolicy::default());
    assert!(matches!(
        c.plan_hire(new(&c, " ", RoleKind::Specialist, None)),
        Err(OrgError::Invalid(_))
    ));
    let mut input = new(&c, "A", RoleKind::Specialist, None);
    input.title = "".into();
    assert!(matches!(c.plan_hire(input), Err(OrgError::Invalid(_))));
}

#[test]
fn only_one_ceo() {
    let mut c = ctx(CompanyPolicy::default());
    hire(&mut c, draft("First", RoleKind::Ceo, None)).unwrap();
    let err = c
        .plan_hire(new(&c, "Second", RoleKind::Ceo, None))
        .unwrap_err();
    assert!(matches!(err, OrgError::Conflict(_)), "{err}");
}

#[test]
fn ceo_cannot_have_a_manager() {
    let mut c = ctx(CompanyPolicy::default());
    let dir = hire(&mut c, draft("Dir", RoleKind::Director, None)).unwrap();
    let err = c
        .plan_hire(new(&c, "Boss", RoleKind::Ceo, Some(dir.id)))
        .unwrap_err();
    assert!(matches!(err, OrgError::Invalid(_)), "{err}");
}

#[test]
fn manager_must_be_in_company_able_and_senior_enough() {
    let mut c = ctx(CompanyPolicy::default());
    let ceo = hire(&mut c, draft("Ceo", RoleKind::Ceo, None)).unwrap();
    let mgr = hire(&mut c, draft("Mgr", RoleKind::Manager, Some(ceo.id))).unwrap();
    let spec = hire(&mut c, draft("Spec", RoleKind::Specialist, Some(mgr.id))).unwrap();

    let outsider = EmployeeId::new();
    assert!(matches!(
        c.plan_hire(new(&c, "X", RoleKind::Specialist, Some(outsider))),
        Err(OrgError::Invalid(m)) if m.contains("same company")
    ));
    assert!(matches!(
        c.plan_hire(new(&c, "X", RoleKind::Specialist, Some(spec.id))),
        Err(OrgError::Invalid(m)) if m.contains("cannot have reports")
    ));
    assert!(matches!(
        c.plan_hire(new(&c, "X", RoleKind::Director, Some(mgr.id))),
        Err(OrgError::Invalid(m)) if m.contains("cannot report to")
    ));
    // Peers of equal rank may report to one another (e.g. sub-department managers).
    assert!(
        c.plan_hire(new(&c, "X", RoleKind::Manager, Some(mgr.id)))
            .is_ok()
    );
}

#[test]
fn retired_manager_is_rejected() {
    let mut c = ctx(CompanyPolicy::default());
    let mut mgr = hire(&mut c, draft("Mgr", RoleKind::Manager, None)).unwrap();
    mgr.status = EmploymentStatus::Retired;
    c.roster.upsert(mgr.clone());
    let err = c
        .plan_hire(new(&c, "X", RoleKind::Specialist, Some(mgr.id)))
        .unwrap_err();
    assert!(matches!(err, OrgError::Conflict(_)), "{err}");
}

#[test]
fn cycles_are_rejected() {
    let mut c = ctx(CompanyPolicy::default());
    let a = hire(&mut c, draft("A", RoleKind::Manager, None)).unwrap();
    let b = hire(&mut c, draft("B", RoleKind::Manager, Some(a.id))).unwrap();
    let d = hire(&mut c, draft("D", RoleKind::Manager, Some(b.id))).unwrap();
    assert!(matches!(
        c.check_manager(a.id, a.role_kind, Some(a.id)),
        Err(OrgError::HierarchyCycle { .. })
    ));
    assert!(matches!(
        c.check_manager(a.id, a.role_kind, Some(b.id)),
        Err(OrgError::HierarchyCycle { .. })
    ));
    let err = c.check_manager(a.id, a.role_kind, Some(d.id)).unwrap_err();
    assert!(
        matches!(err, OrgError::HierarchyCycle { employee, manager, .. } if employee == a.id && manager == d.id)
    );
    assert_eq!(
        err.to_string(),
        "D cannot manage A: it would create a cycle in the chain of command"
    );
    assert!(!err.to_string().contains(&a.id.to_string()));
    assert!(c.check_manager(d.id, d.role_kind, Some(a.id)).is_ok());
}

#[test]
fn company_headcount_limit_ignores_retired() {
    let mut c = ctx(CompanyPolicy {
        max_employees: 2,
        ..Default::default()
    });
    let mut first = hire(&mut c, draft("A", RoleKind::Specialist, None)).unwrap();
    hire(&mut c, draft("B", RoleKind::Specialist, None)).unwrap();
    let err = c
        .plan_hire(new(&c, "C", RoleKind::Specialist, None))
        .unwrap_err();
    assert!(
        matches!(&err, OrgError::PolicyLimit(m) if m.contains("maximum of 2")),
        "{err}"
    );

    first.status = EmploymentStatus::Retired;
    c.roster.upsert(first);
    assert!(
        c.plan_hire(new(&c, "C", RoleKind::Specialist, None))
            .is_ok()
    );
}

#[test]
fn department_limit_is_enforced_per_department() {
    let mut c = ctx(CompanyPolicy {
        max_employees_per_department: 1,
        ..Default::default()
    });
    let dev = add_department(&mut c, "Dev");
    let qa = add_department(&mut c, "QA");
    let in_dept = |c: &CompanyContext, name: &str, d| NewEmployee {
        department_id: Some(d),
        ..new(c, name, RoleKind::Specialist, None)
    };
    let first = in_dept(&c, "A", dev);
    hire(&mut c, first).unwrap();
    let err = c.plan_hire(in_dept(&c, "B", dev)).unwrap_err();
    assert!(
        matches!(&err, OrgError::PolicyLimit(m) if m.contains("Dev")),
        "{err}"
    );
    assert!(c.plan_hire(in_dept(&c, "B", qa)).is_ok());
}

#[test]
fn unknown_department_and_disallowed_tools_are_rejected() {
    let c = ctx(CompanyPolicy {
        allowed_tools: vec!["git".into()],
        ..Default::default()
    });
    let mut input = new(&c, "A", RoleKind::Specialist, None);
    input.department_id = Some(DepartmentId::new());
    assert!(matches!(c.plan_hire(input), Err(OrgError::Invalid(_))));

    let mut input = new(&c, "A", RoleKind::Specialist, None);
    input.profile.tool_permissions = vec!["git".into(), "deploy".into()];
    let err = c.plan_hire(input).unwrap_err();
    assert!(
        matches!(&err, OrgError::PermissionDenied(m) if m.contains("deploy") && !m.contains("git")),
        "{err}"
    );

    let mut input = new(&c, "A", RoleKind::Specialist, None);
    input.profile.dotted_line_departments = vec![DepartmentId::new()];
    assert!(matches!(c.plan_hire(input), Err(OrgError::Invalid(_))));
}
