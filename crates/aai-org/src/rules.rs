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
mod tests;
