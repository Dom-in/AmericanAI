use super::*;
use crate::model::{CompanyPolicy, EmployeeProfile};

fn company() -> Company {
    Company {
        id: CompanyId::new(),
        name: "Acme".into(),
        description: String::new(),
        mission: String::new(),
        monthly_budget_usd: None,
        policy: CompanyPolicy::default(),
        created_at: crate::now(),
        updated_at: crate::now(),
    }
}

fn emp(company: &Company, name: &str, role: RoleKind, manager: Option<EmployeeId>) -> Employee {
    Employee {
        id: EmployeeId::new(),
        company_id: company.id,
        department_id: None,
        manager_id: manager,
        name: name.into(),
        title: name.into(),
        role_kind: role,
        description: String::new(),
        status: EmploymentStatus::Available,
        profile: EmployeeProfile::default(),
        created_at: crate::now(),
        updated_at: crate::now(),
        last_active_at: None,
    }
}

/// ceo -> (dir_a -> (a1, a2), dir_b -> b1)
fn sample() -> (Company, Roster, [EmployeeId; 6]) {
    let c = company();
    let ceo = emp(&c, "Ceo", RoleKind::Ceo, None);
    let dir_a = emp(&c, "Dir A", RoleKind::Director, Some(ceo.id));
    let dir_b = emp(&c, "Dir B", RoleKind::Director, Some(ceo.id));
    let a1 = emp(&c, "A1", RoleKind::Specialist, Some(dir_a.id));
    let a2 = emp(&c, "A2", RoleKind::Specialist, Some(dir_a.id));
    let b1 = emp(&c, "B1", RoleKind::Specialist, Some(dir_b.id));
    let ids = [ceo.id, dir_a.id, dir_b.id, a1.id, a2.id, b1.id];
    (c, Roster::new(vec![ceo, dir_a, dir_b, a1, a2, b1]), ids)
}

#[test]
fn reports_span_and_chain() {
    let (_, roster, [ceo, dir_a, dir_b, a1, a2, b1]) = sample();
    let ids = |v: Vec<&Employee>| v.into_iter().map(|e| e.id).collect::<Vec<_>>();
    assert_eq!(ids(roster.direct_reports(ceo)), vec![dir_a, dir_b]);
    assert_eq!(ids(roster.direct_reports(a1)), vec![]);
    assert_eq!(ids(roster.span(ceo)), vec![dir_a, dir_b, a1, a2, b1]);
    assert_eq!(ids(roster.span(dir_b)), vec![b1]);
    assert_eq!(ids(roster.chain_of_command(a2)), vec![dir_a, ceo]);
    assert!(roster.chain_of_command(ceo).is_empty());
    assert!(roster.is_above(ceo, b1));
    assert!(!roster.is_above(dir_a, b1));
}

#[test]
fn cycle_detection() {
    let (_, roster, [ceo, dir_a, dir_b, a1, _, _]) = sample();
    assert!(
        roster.would_create_cycle(ceo, ceo),
        "self-management is a cycle"
    );
    assert!(
        roster.would_create_cycle(ceo, a1),
        "the CEO reporting to a descendant is a cycle"
    );
    assert!(roster.would_create_cycle(dir_a, a1));
    assert!(
        !roster.would_create_cycle(a1, dir_b),
        "moving sideways is fine"
    );
    assert!(!roster.would_create_cycle(dir_a, dir_b));
}

#[test]
fn traversals_terminate_on_corrupt_cycles() {
    let c = company();
    let mut a = emp(&c, "A", RoleKind::Manager, None);
    let b = emp(&c, "B", RoleKind::Manager, Some(a.id));
    a.manager_id = Some(b.id);
    let (a_id, b_id) = (a.id, b.id);
    let roster = Roster::new(vec![a, b]);
    assert_eq!(roster.chain_of_command(a_id).len(), 1);
    assert_eq!(roster.span(a_id).len(), 1);
    assert!(roster.would_create_cycle(a_id, b_id));
    let err = build_org_chart(&c, &[], &roster).unwrap_err();
    assert!(
        matches!(err, OrgError::Storage(StorageError::Corrupt(_))),
        "{err}"
    );
}

#[test]
fn chart_is_a_tree_with_spans_and_skips_retired() {
    let (c, mut roster, [ceo, dir_a, _, a1, _, _]) = sample();
    let mut retired = roster.get(a1).unwrap().clone();
    retired.status = EmploymentStatus::Retired;
    roster.upsert(retired);

    let chart = build_org_chart(&c, &[], &roster).unwrap();
    assert_eq!(chart.headcount, 5);
    assert_eq!(chart.roots.len(), 1);
    let root = &chart.roots[0];
    assert_eq!(root.employee.id, ceo);
    assert_eq!(root.span, 4);
    assert_eq!(root.flatten().len(), 5);
    let a = root
        .reports
        .iter()
        .find(|n| n.employee.id == dir_a)
        .unwrap();
    assert_eq!(a.span, 1);
    assert!(root.flatten().iter().all(|n| n.employee.id != a1));
}

#[test]
fn employees_under_a_retired_manager_surface_as_roots() {
    let (c, mut roster, [ceo, dir_a, _, a1, a2, _]) = sample();
    let mut gone = roster.get(dir_a).unwrap().clone();
    gone.status = EmploymentStatus::Retired;
    roster.upsert(gone);
    let chart = build_org_chart(&c, &[], &roster).unwrap();
    let roots: Vec<_> = chart.roots.iter().map(|n| n.employee.id).collect();
    assert_eq!(roots[0], ceo);
    assert!(roots.contains(&a1) && roots.contains(&a2));
}

#[test]
fn department_subtree_includes_nested_children() {
    let c = company();
    let dept = |name: &str, parent: Option<DepartmentId>| Department {
        id: DepartmentId::new(),
        company_id: c.id,
        parent_id: parent,
        name: name.into(),
        description: String::new(),
        head_id: None,
        created_at: crate::now(),
        updated_at: crate::now(),
    };
    let root = dept("Eng", None);
    let child = dept("Backend", Some(root.id));
    let grandchild = dept("Storage", Some(child.id));
    let other = dept("Design", None);
    // Deliberately list children before parents.
    let all = vec![
        grandchild.clone(),
        other.clone(),
        child.clone(),
        root.clone(),
    ];
    let tree = department_subtree(&all, root.id);
    assert_eq!(tree, HashSet::from([root.id, child.id, grandchild.id]));
    assert_eq!(
        department_subtree(&all, child.id),
        HashSet::from([child.id, grandchild.id])
    );
}

#[test]
fn stats_count_everything() {
    let (c, mut roster, [_, _, _, a1, a2, _]) = sample();
    for (id, status) in [
        (a1, EmploymentStatus::Retired),
        (a2, EmploymentStatus::Working),
    ] {
        let mut e = roster.get(id).unwrap().clone();
        e.status = status;
        roster.upsert(e);
    }
    let stats = compute_stats(&c, &[], &roster);
    assert_eq!(stats.headcount, 5);
    assert_eq!(stats.retired, 1);
    assert_eq!(stats.by_status[&EmploymentStatus::Working], 1);
    assert_eq!(stats.by_status[&EmploymentStatus::Available], 4);
    assert_eq!(stats.by_status.len(), EmploymentStatus::ALL.len());
    assert_eq!(stats.by_role[&RoleKind::Director], 2);
    assert_eq!(stats.by_role[&RoleKind::Specialist], 2);
    assert_eq!(stats.by_department.len(), 1);
    assert_eq!(stats.by_department[0].department_id, None);
    assert_eq!(stats.by_department[0].headcount, 5);
    assert_eq!(stats.open_positions, 45);
}
