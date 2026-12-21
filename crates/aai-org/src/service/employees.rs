//! Employee lifecycle: hiring, changes, status, retirement.

use super::{OrgService, load_context, load_context_of_employee};
use crate::error::{OrgError, OrgResult};
use crate::model::{
    Employee, EmployeePatch, EmployeeProfile, EmploymentStatus, NewEmployee, TransitionDenied,
    required_text,
};
use crate::repo::{DepartmentRepo, EmployeeRepo};
use crate::rules::{CompanyContext, ensure_employed};
use aai_core::id::{DepartmentId, EmployeeId};
use aai_core::{ApprovalPolicy, EventKind};
use serde_json::json;
use sqlx::SqliteConnection;

/// Validate, insert and add to the context. The single code path through which
/// employees come into existence (direct hires, templates and recruitment).
pub(crate) async fn hire_in(
    conn: &mut SqliteConnection,
    ctx: &mut CompanyContext,
    input: NewEmployee,
) -> OrgResult<Employee> {
    let employee = ctx.plan_hire(input)?;
    EmployeeRepo::insert(conn, &employee).await?;
    ctx.roster.upsert(employee.clone());
    Ok(employee)
}

/// Activity-feed line for a hire.
pub(crate) fn hired_summary(ctx: &CompanyContext, e: &Employee) -> String {
    match ctx.department_name(e.department_id) {
        Some(dept) => format!(
            "Hired {} as {} in {} at \"{}\"",
            e.name, e.title, dept, ctx.company.name
        ),
        None => format!(
            "Hired {} as {} at \"{}\"",
            e.name, e.title, ctx.company.name
        ),
    }
}

/// Event payload for a hire.
pub(crate) fn hired_payload(e: &Employee) -> serde_json::Value {
    json!({
        "company_id": e.company_id,
        "employee_id": e.id,
        "department_id": e.department_id,
        "manager_id": e.manager_id,
        "role_kind": e.role_kind,
        "title": e.title,
    })
}

fn updated_payload(e: &Employee, change: &str) -> serde_json::Value {
    json!({ "company_id": e.company_id, "employee_id": e.id, "change": change })
}

fn transition_error(
    from: EmploymentStatus,
    to: EmploymentStatus,
    reason: impl Into<String>,
) -> OrgError {
    OrgError::InvalidTransition {
        from,
        to,
        reason: reason.into(),
    }
}

impl OrgService {
    /// Hire an employee directly. Enforces company policy limits and hierarchy
    /// integrity; the new employee starts as `available`.
    pub async fn hire_employee(&self, input: NewEmployee) -> OrgResult<Employee> {
        let mut tx = self.begin().await?;
        let mut ctx = load_context(&mut tx, input.company_id).await?;
        let employee = hire_in(&mut tx, &mut ctx, input).await?;
        tx.commit().await?;
        self.emit(
            EventKind::EmployeeHired,
            hired_summary(&ctx, &employee),
            hired_payload(&employee),
        );
        Ok(employee)
    }

    /// Change name, title or description.
    pub async fn update_employee(
        &self,
        id: EmployeeId,
        patch: EmployeePatch,
    ) -> OrgResult<Employee> {
        let mut tx = self.begin().await?;
        let (_, mut employee) = load_context_of_employee(&mut tx, id).await?;
        ensure_employed(&employee)?;
        let before = employee.clone();
        if let Some(name) = patch.name {
            employee.name = required_text("employee name", &name)?;
        }
        if let Some(title) = patch.title {
            employee.title = required_text("employee title", &title)?;
        }
        if let Some(description) = patch.description {
            employee.description = description.trim().to_string();
        }
        if let Some(rule) = patch.approval_policy {
            employee.profile.approval_policy = Some(rule);
        }
        if employee == before {
            return Ok(employee);
        }
        employee.updated_at = crate::now();
        EmployeeRepo::update(&mut tx, &employee).await?;
        tx.commit().await?;
        self.emit(
            EventKind::EmployeeUpdated,
            format!("Updated details of {} ({})", employee.name, employee.title),
            updated_payload(&employee, "details"),
        );
        Ok(employee)
    }

    /// Give an employee, also one who left, the approval rule their job
    /// promised. Does nothing when they have a rule already.
    pub async fn keep_approval_policy(
        &self,
        id: EmployeeId,
        rule: ApprovalPolicy,
    ) -> OrgResult<Employee> {
        let mut tx = self.begin().await?;
        let (_, mut employee) = load_context_of_employee(&mut tx, id).await?;
        if employee.profile.approval_policy.is_some() {
            return Ok(employee);
        }
        employee.profile.approval_policy = Some(rule);
        employee.updated_at = crate::now();
        EmployeeRepo::update(&mut tx, &employee).await?;
        tx.commit().await?;
        self.emit(
            EventKind::EmployeeUpdated,
            format!("Updated the profile of {}", employee.name),
            updated_payload(&employee, "profile"),
        );
        Ok(employee)
    }

    /// Replace an employee's profile (skills, personality, tools, model policy...).
    /// Tool permissions must stay within the company's allowed tools.
    pub async fn update_profile(
        &self,
        id: EmployeeId,
        profile: EmployeeProfile,
    ) -> OrgResult<Employee> {
        let mut tx = self.begin().await?;
        let (ctx, mut employee) = load_context_of_employee(&mut tx, id).await?;
        ensure_employed(&employee)?;
        let profile = profile.sanitized(&employee.name)?;
        ctx.check_profile(&profile)?;
        if profile == employee.profile {
            return Ok(employee);
        }
        employee.profile = profile;
        employee.updated_at = crate::now();
        EmployeeRepo::update(&mut tx, &employee).await?;
        tx.commit().await?;
        self.emit(
            EventKind::EmployeeUpdated,
            format!("Updated profile of {}", employee.name),
            updated_payload(&employee, "profile"),
        );
        Ok(employee)
    }

    /// Change who an employee reports to (`None` detaches them from any manager).
    /// Rejects managers from other companies, cycles, and managers for a CEO.
    pub async fn change_manager(
        &self,
        id: EmployeeId,
        manager: Option<EmployeeId>,
    ) -> OrgResult<Employee> {
        let mut tx = self.begin().await?;
        let (ctx, mut employee) = load_context_of_employee(&mut tx, id).await?;
        ensure_employed(&employee)?;
        ctx.check_manager(id, employee.role_kind, manager)?;
        if employee.manager_id == manager {
            return Ok(employee);
        }
        let previous = employee.manager_id;
        employee.manager_id = manager;
        employee.updated_at = crate::now();
        EmployeeRepo::update(&mut tx, &employee).await?;
        tx.commit().await?;
        let summary = match manager.and_then(|m| ctx.roster.get(m)) {
            Some(m) => format!("{} now reports to {}", employee.name, m.name),
            None => format!("{} no longer reports to anyone", employee.name),
        };
        self.emit(
            EventKind::EmployeeUpdated,
            summary,
            json!({
                "company_id": employee.company_id,
                "employee_id": id,
                "change": "manager",
                "from": previous,
                "to": manager,
            }),
        );
        Ok(employee)
    }

    /// Move an employee to another department of the same company (`None`
    /// unassigns). Enforces the per-department limit. If the employee headed
    /// the department they leave, that department loses its head.
    pub async fn move_department(
        &self,
        id: EmployeeId,
        department: Option<DepartmentId>,
    ) -> OrgResult<Employee> {
        let mut tx = self.begin().await?;
        let (ctx, mut employee) = load_context_of_employee(&mut tx, id).await?;
        ensure_employed(&employee)?;
        if employee.department_id == department {
            return Ok(employee);
        }
        if let Some(target) = department {
            ctx.check_department_capacity(target)?;
        }
        let now = crate::now();
        let previous = employee.department_id;
        if let Some(old) = previous.and_then(|d| ctx.departments.iter().find(|x| x.id == d))
            && old.head_id == Some(id)
        {
            let mut old = old.clone();
            old.head_id = None;
            old.updated_at = now;
            DepartmentRepo::update(&mut tx, &old).await?;
        }
        employee.department_id = department;
        employee.updated_at = now;
        EmployeeRepo::update(&mut tx, &employee).await?;
        tx.commit().await?;
        let summary = match ctx.department_name(department) {
            Some(name) => format!("{} moved to department \"{name}\"", employee.name),
            None => format!("{} is no longer assigned to a department", employee.name),
        };
        self.emit(
            EventKind::EmployeeUpdated,
            summary,
            json!({
                "company_id": employee.company_id,
                "employee_id": id,
                "change": "department",
                "from": previous,
                "to": department,
            }),
        );
        Ok(employee)
    }

    /// Change an employee's status according to the transition table
    /// ([`EmploymentStatus::check_transition`]).
    ///
    /// * Setting the current status again is a no-op.
    /// * `retired` is refused here: use [`OrgService::retire_employee`], which
    ///   also reassigns reports.
    /// * Leaving `suspended` is refused here: use [`OrgService::reinstate_employee`].
    /// * Entering `working` respects the policy's `max_concurrent_working`.
    pub async fn change_status(&self, id: EmployeeId, to: EmploymentStatus) -> OrgResult<Employee> {
        let mut tx = self.begin().await?;
        let (ctx, mut employee) = load_context_of_employee(&mut tx, id).await?;
        let from = employee.status;
        match from.check_transition(to) {
            Ok(()) => {}
            Err(TransitionDenied::NoChange) => return Ok(employee),
            Err(denied) => return Err(transition_error(from, to, denied.reason())),
        }
        if to == EmploymentStatus::Retired {
            return Err(transition_error(
                from,
                to,
                "retire the employee explicitly so their reports are reassigned",
            ));
        }
        if to == EmploymentStatus::Working {
            let max = ctx.company.policy.max_concurrent_working as usize;
            if ctx.roster.count_with_status(EmploymentStatus::Working) >= max {
                return Err(OrgError::PolicyLimit(format!(
                    "\"{}\" already has the maximum of {max} employees working at the same time",
                    ctx.company.name
                )));
            }
        }
        let now = crate::now();
        employee.status = to;
        employee.updated_at = now;
        if to.is_engaged() {
            employee.last_active_at = Some(now);
        }
        EmployeeRepo::update(&mut tx, &employee).await?;
        tx.commit().await?;
        self.emit(
            EventKind::EmployeeStatusChanged,
            format!("{} is now {to} (was {from})", employee.name),
            json!({ "company_id": employee.company_id, "employee_id": id, "from": from, "to": to }),
        );
        Ok(employee)
    }

    /// Bring a suspended employee back to `available`. The only way out of
    /// suspension other than retirement. A retired employee comes back through
    /// [`OrgService::bring_back_employee`].
    pub async fn reinstate_employee(&self, id: EmployeeId) -> OrgResult<Employee> {
        let mut tx = self.begin().await?;
        let (_, mut employee) = load_context_of_employee(&mut tx, id).await?;
        let from = employee.status;
        if from != EmploymentStatus::Suspended {
            return Err(transition_error(
                from,
                EmploymentStatus::Available,
                "only a suspended employee can be reinstated",
            ));
        }
        employee.status = EmploymentStatus::Available;
        employee.updated_at = crate::now();
        EmployeeRepo::update(&mut tx, &employee).await?;
        tx.commit().await?;
        self.emit(
            EventKind::EmployeeStatusChanged,
            format!("{} was reinstated and is available again", employee.name),
            json!({
                "company_id": employee.company_id,
                "employee_id": id,
                "from": from,
                "to": employee.status,
                "reinstated": true,
            }),
        );
        Ok(employee)
    }

    /// Retire an employee. The record is kept (status `retired`, never deleted);
    /// their direct reports are reassigned to the retiree's own manager, and
    /// departments they headed lose their head.
    pub async fn retire_employee(&self, id: EmployeeId) -> OrgResult<Employee> {
        let mut tx = self.begin().await?;
        let (ctx, mut employee) = load_context_of_employee(&mut tx, id).await?;
        let from = employee.status;
        if let Err(denied) = from.check_transition(EmploymentStatus::Retired) {
            let reason = match denied {
                TransitionDenied::NoChange | TransitionDenied::Terminal => {
                    "the employee is already retired"
                }
                other => other.reason(),
            };
            return Err(transition_error(from, EmploymentStatus::Retired, reason));
        }
        let now = crate::now();
        let new_manager = employee.manager_id;

        let mut reassigned = Vec::new();
        for report in ctx.roster.direct_reports(id) {
            let mut report = report.clone();
            report.manager_id = new_manager;
            report.updated_at = now;
            EmployeeRepo::update(&mut tx, &report).await?;
            reassigned.push(report.id);
        }
        let mut vacated = Vec::new();
        for department in ctx.departments.iter().filter(|d| d.head_id == Some(id)) {
            let mut department = department.clone();
            department.head_id = None;
            department.updated_at = now;
            DepartmentRepo::update(&mut tx, &department).await?;
            vacated.push(department.id);
        }
        employee.status = EmploymentStatus::Retired;
        employee.updated_at = now;
        EmployeeRepo::update(&mut tx, &employee).await?;
        tx.commit().await?;

        let mut summary = format!("{} ({}) retired", employee.name, employee.title);
        if !reassigned.is_empty() {
            match new_manager.and_then(|m| ctx.roster.get(m)) {
                Some(m) => summary.push_str(&format!(
                    "; {} report(s) now report to {}",
                    reassigned.len(),
                    m.name
                )),
                None => summary.push_str(&format!(
                    "; {} report(s) now have no manager",
                    reassigned.len()
                )),
            }
        }
        self.emit(
            EventKind::EmployeeRetired,
            summary,
            json!({
                "company_id": employee.company_id,
                "employee_id": id,
                "previous_status": from,
                "reassigned_reports": reassigned,
                "new_manager_id": new_manager,
                "vacated_departments": vacated,
            }),
        );
        Ok(employee)
    }
}
