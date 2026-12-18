//! Business rules evaluated against a consistent snapshot of one company.
//!
//! [`CompanyContext`] is loaded once per operation (inside the operation's
//! transaction) and every check below is a pure function of it. The service
//! layer is then a thin shell: load context, check rules, write rows, emit events.

use crate::error::{OrgError, OrgResult};
use crate::hierarchy::Roster;
use crate::model::{
    Company, Department, Employee, EmployeeProfile, EmploymentStatus, NewEmployee, RoleKind,
    required_text,
};
use crate::tools;
use aai_core::id::{DepartmentId, EmployeeId};

/// Everything needed to validate a change to one company.
#[derive(Debug, Clone)]
pub(crate) struct CompanyContext {
    pub company: Company,
    pub departments: Vec<Department>,
    pub roster: Roster,
}

impl CompanyContext {
    pub fn department(&self, id: DepartmentId) -> OrgResult<&Department> {
        self.departments.iter().find(|d| d.id == id).ok_or_else(|| {
            OrgError::Invalid(format!(
                "department {id} does not belong to company \"{}\"",
                self.company.name
            ))
        })
    }

    pub fn department_name(&self, id: Option<DepartmentId>) -> Option<String> {
        id.and_then(|id| self.departments.iter().find(|d| d.id == id))
            .map(|d| d.name.clone())
    }

    pub fn employee(&self, id: EmployeeId) -> OrgResult<&Employee> {
        self.roster.get(id).ok_or(OrgError::EmployeeNotFound(id))
    }

    /// The company must have room for one more employee.
    pub fn check_headcount(&self) -> OrgResult<()> {
        let max = self.company.policy.max_employees as usize;
        if self.roster.headcount() >= max {
            return Err(OrgError::PolicyLimit(format!(
                "\"{}\" already has the maximum of {max} employees",
                self.company.name
            )));
        }
        Ok(())
    }

    /// `department` must have room for one more employee.
    pub fn check_department_capacity(&self, department: DepartmentId) -> OrgResult<()> {
        let dept = self.department(department)?;
        let max = self.company.policy.max_employees_per_department as usize;
        if self.roster.department_headcount(department) >= max {
            return Err(OrgError::PolicyLimit(format!(
                "department \"{}\" already has the maximum of {max} employees",
                dept.name
            )));
        }
        Ok(())
    }

    /// Every tool in the profile must be allowed by company policy, and every
    /// dotted-line department must belong to this company.
    pub fn check_profile(&self, profile: &EmployeeProfile) -> OrgResult<()> {
        let forbidden = tools::missing_from(
            &profile.tool_permissions,
            &self.company.policy.allowed_tools,
        );
        if !forbidden.is_empty() {
            return Err(OrgError::PermissionDenied(format!(
                "company policy of \"{}\" does not allow these tools: {}",
                self.company.name,
                forbidden.join(", ")
            )));
        }
        for d in &profile.dotted_line_departments {
            self.department(*d)?;
        }
        Ok(())
    }

    /// The cycle error, naming both employees by display name (their id when
    /// the roster does not know them).
    fn cycle(&self, employee: EmployeeId, manager: EmployeeId) -> OrgError {
        let name = |id: EmployeeId| {
            self.roster
                .get(id)
                .map(|e| e.name.trim())
                .filter(|n| !n.is_empty())
                .map_or_else(|| id.to_string(), str::to_string)
        };
        OrgError::HierarchyCycle {
            employee,
            manager,
            employee_name: name(employee),
            manager_name: name(manager),
        }
    }

    /// Hierarchy integrity for "`employee` (of kind `role`) reports to `manager`".
    ///
    /// * a CEO has no manager;
    /// * the manager is a non-retired employee of the same company;
    /// * the manager's kind may manage and is not junior to the report;
    /// * the link does not create a cycle.
    pub fn check_manager(
        &self,
        employee: EmployeeId,
        role: RoleKind,
        manager: Option<EmployeeId>,
    ) -> OrgResult<()> {
        let Some(manager_id) = manager else {
            return Ok(());
        };
        if role == RoleKind::Ceo {
            return Err(OrgError::Invalid("a CEO has no manager".into()));
        }
        if manager_id == employee {
            return Err(self.cycle(employee, manager_id));
        }
        let Some(mgr) = self.roster.get(manager_id) else {
            return Err(OrgError::Invalid(format!(
                "manager {manager_id} is not an employee of company \"{}\"; a manager must be in the same company",
                self.company.name
            )));
        };
        if self.roster.would_create_cycle(employee, manager_id) {
            return Err(self.cycle(employee, manager_id));
        }
        if !mgr.is_employed() {
            return Err(OrgError::Conflict(format!(
                "{} is retired and cannot manage anyone",
                mgr.name
            )));
        }
        if !mgr.role_kind.can_manage() {
            return Err(OrgError::Invalid(format!(
                "{} is a {} and cannot have reports; promote them or choose a manager, director or the CEO",
                mgr.name, mgr.role_kind
            )));
        }
        if mgr.role_kind.rank() < role.rank() {
            return Err(OrgError::Invalid(format!(
                "a {role} cannot report to {} who is a {}",
                mgr.name, mgr.role_kind
            )));
        }
        Ok(())
    }

    /// Validate a hire against every rule and build the employee record.
    /// Nothing is written; the caller persists the result.
    pub fn plan_hire(&self, input: NewEmployee) -> OrgResult<Employee> {
        if input.company_id != self.company.id {
            return Err(OrgError::Invalid(
                "the hire targets a different company than the one loaded".into(),
            ));
        }
        let name = required_text("employee name", &input.name)?;
        let title = required_text("employee title", &input.title)?;
        let profile = input.profile.sanitized(&name)?;
        self.check_profile(&profile)?;

        if input.role_kind == RoleKind::Ceo
            && let Some(ceo) = self.roster.ceo()
        {
            return Err(OrgError::Conflict(format!(
                "\"{}\" already has a CEO ({}); a company has at most one",
                self.company.name, ceo.name
            )));
        }
        let id = EmployeeId::new();
        self.check_manager(id, input.role_kind, input.manager_id)?;

        self.check_headcount()?;
        if let Some(department) = input.department_id {
            self.check_department_capacity(department)?;
        }

        let now = crate::now();
        Ok(Employee {
            id,
            company_id: self.company.id,
            department_id: input.department_id,
            manager_id: input.manager_id,
            name,
            title,
            role_kind: input.role_kind,
            description: input.description.trim().to_string(),
            status: EmploymentStatus::Available,
            profile,
            created_at: now,
            updated_at: now,
            last_active_at: None,
        })
    }
}

/// Reject changes to an employee who has left the company.
pub(crate) fn ensure_employed(e: &Employee) -> OrgResult<()> {
    if e.is_employed() {
        Ok(())
    } else {
        Err(OrgError::Conflict(format!(
            "{} is retired; retired employees cannot be changed",
            e.name
        )))
    }
}

#[cfg(test)]
mod tests {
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
}
