//! Pure, in-memory hierarchy logic.
//!
//! A [`Roster`] is a snapshot of every employee of one company. All structural
//! questions (who reports to whom, would this change create a cycle, what does
//! the org chart look like) are answered here without touching the database,
//! which keeps the rules easy to test and impossible to half-apply.

use crate::error::{OrgError, OrgResult};
use crate::model::{Company, Department, Employee, EmployeeSummary, EmploymentStatus, RoleKind};
use aai_core::id::{CompanyId, DepartmentId, EmployeeId};
use aai_storage::StorageError;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Snapshot of all employees (retired included) of a single company.
#[derive(Debug, Clone, Default)]
pub struct Roster {
    employees: Vec<Employee>,
    index: HashMap<EmployeeId, usize>,
}

impl Roster {
    pub fn new(employees: Vec<Employee>) -> Self {
        let index = employees
            .iter()
            .enumerate()
            .map(|(i, e)| (e.id, i))
            .collect();
        Self { employees, index }
    }

    pub fn get(&self, id: EmployeeId) -> Option<&Employee> {
        self.index.get(&id).map(|&i| &self.employees[i])
    }

    /// Insert a new employee or replace the stored copy of an existing one.
    pub fn upsert(&mut self, employee: Employee) {
        match self.index.get(&employee.id) {
            Some(&i) => self.employees[i] = employee,
            None => {
                self.index.insert(employee.id, self.employees.len());
                self.employees.push(employee);
            }
        }
    }

    /// Every employee, retired included, in hiring order.
    pub fn all(&self) -> &[Employee] {
        &self.employees
    }

    /// Employees that are still part of the company.
    pub fn employed(&self) -> impl Iterator<Item = &Employee> {
        self.employees.iter().filter(|e| e.is_employed())
    }

    /// Number of non-retired employees.
    pub fn headcount(&self) -> usize {
        self.employed().count()
    }

    /// Number of non-retired employees assigned to `department`.
    pub fn department_headcount(&self, department: DepartmentId) -> usize {
        self.employed()
            .filter(|e| e.department_id == Some(department))
            .count()
    }

    pub fn count_with_status(&self, status: EmploymentStatus) -> usize {
        self.employees.iter().filter(|e| e.status == status).count()
    }

    /// The company's current (non-retired) CEO.
    pub fn ceo(&self) -> Option<&Employee> {
        self.employed().find(|e| e.role_kind == RoleKind::Ceo)
    }

    /// Non-retired employees whose manager is `id`, most senior first.
    pub fn direct_reports(&self, id: EmployeeId) -> Vec<&Employee> {
        let mut reports: Vec<&Employee> = self
            .employed()
            .filter(|e| e.manager_id == Some(id))
            .collect();
        sort_for_display(&mut reports);
        reports
    }

    /// All non-retired employees below `id`, at any depth, breadth-first.
    pub fn span(&self, id: EmployeeId) -> Vec<&Employee> {
        let mut seen: HashSet<EmployeeId> = HashSet::from([id]);
        let mut out = Vec::new();
        let mut frontier = vec![id];
        while !frontier.is_empty() {
            let mut next = Vec::new();
            for manager in frontier {
                for report in self.direct_reports(manager) {
                    if seen.insert(report.id) {
                        out.push(report);
                        next.push(report.id);
                    }
                }
            }
            frontier = next;
        }
        out
    }

    /// Managers above `id`, nearest first, ending at the top of the hierarchy.
    /// Terminates even on corrupt (cyclic) data.
    pub fn chain_of_command(&self, id: EmployeeId) -> Vec<&Employee> {
        let mut seen: HashSet<EmployeeId> = HashSet::from([id]);
        let mut chain = Vec::new();
        let mut cursor = self.get(id).and_then(|e| e.manager_id);
        while let Some(manager_id) = cursor {
            if !seen.insert(manager_id) {
                break;
            }
            match self.get(manager_id) {
                Some(manager) => {
                    chain.push(manager);
                    cursor = manager.manager_id;
                }
                None => break,
            }
        }
        chain
    }

    /// Whether `ancestor` sits somewhere above `employee` in the chain of command.
    pub fn is_above(&self, ancestor: EmployeeId, employee: EmployeeId) -> bool {
        self.chain_of_command(employee)
            .iter()
            .any(|m| m.id == ancestor)
    }

    /// Would making `new_manager` the manager of `employee` create a reporting loop?
    /// True when they are the same person or `employee` is already above `new_manager`.
    pub fn would_create_cycle(&self, employee: EmployeeId, new_manager: EmployeeId) -> bool {
        employee == new_manager || self.is_above(employee, new_manager)
    }
}

/// Order employees the way a chart reads: most senior first, then by name.
fn sort_for_display(list: &mut [&Employee]) {
    list.sort_by(|a, b| {
        b.role_kind
            .rank()
            .cmp(&a.role_kind.rank())
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.id.cmp(&b.id))
    });
}

/// `root` plus every department below it.
pub fn department_subtree(departments: &[Department], root: DepartmentId) -> HashSet<DepartmentId> {
    let mut tree: HashSet<DepartmentId> = HashSet::from([root]);
    // Each pass adds at least one department or stops, so this terminates even
    // if parent links were corrupt.
    loop {
        let before = tree.len();
        for d in departments {
            if d.parent_id.is_some_and(|p| tree.contains(&p)) {
                tree.insert(d.id);
            }
        }
        if tree.len() == before {
            return tree;
        }
    }
}

/// One box of the org chart with everyone below it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrgNode {
    pub employee: EmployeeSummary,
    /// Number of employees below this one at any depth.
    pub span: usize,
    pub reports: Vec<OrgNode>,
}

impl OrgNode {
    /// This node and all nodes below it, depth-first.
    pub fn flatten(&self) -> Vec<&OrgNode> {
        let mut out = vec![self];
        for r in &self.reports {
            out.extend(r.flatten());
        }
        out
    }
}

/// A department as shown next to the org chart.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DepartmentSummary {
    pub id: DepartmentId,
    pub name: String,
    pub parent_id: Option<DepartmentId>,
    pub head_id: Option<EmployeeId>,
    pub headcount: usize,
}

/// The reporting tree of a company, ready for a UI org chart.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrgChart {
    pub company_id: CompanyId,
    pub company_name: String,
    /// Non-retired employees; equals the number of nodes in the tree.
    pub headcount: usize,
    /// Employees with no manager. Normally just the CEO; others appear here
    /// while a company is being assembled or after a CEO retires.
    pub roots: Vec<OrgNode>,
    pub departments: Vec<DepartmentSummary>,
}

/// Build the org chart from a snapshot. Retired employees are left out.
pub fn build_org_chart(
    company: &Company,
    departments: &[Department],
    roster: &Roster,
) -> OrgResult<OrgChart> {
    let names: HashMap<DepartmentId, &str> = departments
        .iter()
        .map(|d| (d.id, d.name.as_str()))
        .collect();
    let mut children: HashMap<EmployeeId, Vec<&Employee>> = HashMap::new();
    let mut roots: Vec<&Employee> = Vec::new();
    for e in roster.employed() {
        // A manager that is missing or retired cannot anchor a subtree; show the
        // employee at the top rather than silently dropping them.
        match e
            .manager_id
            .and_then(|m| roster.get(m))
            .filter(|m| m.is_employed())
        {
            Some(manager) => children.entry(manager.id).or_default().push(e),
            None => roots.push(e),
        }
    }
    sort_for_display(&mut roots);
    for list in children.values_mut() {
        sort_for_display(list);
    }

    let mut placed = 0usize;
    let roots: Vec<OrgNode> = roots
        .into_iter()
        .map(|e| build_node(e, &children, &names, &mut placed))
        .collect();
    let headcount = roster.headcount();
    if placed != headcount {
        // Only possible if the manager links contain a loop, which the service
        // layer never writes.
        return Err(OrgError::Storage(StorageError::Corrupt(format!(
            "reporting cycle among employees of company {}: {} of {headcount} employees are reachable from the top",
            company.id, placed
        ))));
    }

    let departments = departments
        .iter()
        .map(|d| DepartmentSummary {
            id: d.id,
            name: d.name.clone(),
            parent_id: d.parent_id,
            head_id: d.head_id,
            headcount: roster.department_headcount(d.id),
        })
        .collect();
    Ok(OrgChart {
        company_id: company.id,
        company_name: company.name.clone(),
        headcount,
        roots,
        departments,
    })
}

fn build_node(
    e: &Employee,
    children: &HashMap<EmployeeId, Vec<&Employee>>,
    names: &HashMap<DepartmentId, &str>,
    placed: &mut usize,
) -> OrgNode {
    *placed += 1;
    let reports: Vec<OrgNode> = children
        .get(&e.id)
        .map(|list| {
            list.iter()
                .map(|r| build_node(r, children, names, placed))
                .collect()
        })
        .unwrap_or_default();
    let span = reports.iter().map(|r| r.span + 1).sum();
    let department_name = e
        .department_id
        .and_then(|d| names.get(&d))
        .map(|n| (*n).to_string());
    OrgNode {
        employee: EmployeeSummary::of(e, department_name),
        span,
        reports,
    }
}

/// Headcount of one department (or of employees without a department).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DepartmentHeadcount {
    /// `None` groups employees that are not assigned to any department.
    pub department_id: Option<DepartmentId>,
    pub name: String,
    pub headcount: usize,
}

/// Aggregate numbers about a company's workforce.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompanyStats {
    pub company_id: CompanyId,
    /// Non-retired employees.
    pub headcount: usize,
    pub retired: usize,
    pub departments: usize,
    /// Count per status; every status is present, including zeroes and `retired`.
    pub by_status: BTreeMap<EmploymentStatus, usize>,
    /// Non-retired employees per role kind; every kind is present.
    pub by_role: BTreeMap<RoleKind, usize>,
    /// Non-retired employees per department, in department creation order,
    /// followed by an unassigned bucket when it is not empty.
    pub by_department: Vec<DepartmentHeadcount>,
    /// How many more employees the company policy allows to be hired.
    pub open_positions: usize,
}

pub fn compute_stats(
    company: &Company,
    departments: &[Department],
    roster: &Roster,
) -> CompanyStats {
    let by_status = EmploymentStatus::ALL
        .iter()
        .map(|&s| (s, roster.count_with_status(s)))
        .collect();
    let by_role = RoleKind::ALL
        .iter()
        .map(|&r| (r, roster.employed().filter(|e| e.role_kind == r).count()))
        .collect();
    let mut by_department: Vec<DepartmentHeadcount> = departments
        .iter()
        .map(|d| DepartmentHeadcount {
            department_id: Some(d.id),
            name: d.name.clone(),
            headcount: roster.department_headcount(d.id),
        })
        .collect();
    let unassigned = roster
        .employed()
        .filter(|e| e.department_id.is_none())
        .count();
    if unassigned > 0 {
        by_department.push(DepartmentHeadcount {
            department_id: None,
            name: "Unassigned".to_string(),
            headcount: unassigned,
        });
    }
    let headcount = roster.headcount();
    CompanyStats {
        company_id: company.id,
        headcount,
        retired: roster.count_with_status(EmploymentStatus::Retired),
        departments: departments.len(),
        by_status,
        by_role,
        by_department,
        open_positions: (company.policy.max_employees as usize).saturating_sub(headcount),
    }
}

#[cfg(test)]
mod tests {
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
}
