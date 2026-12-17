//! Department lifecycle.

use super::{OrgService, load_context, load_context_of_department};
use crate::error::{OrgError, OrgResult};
use crate::model::{Department, NewDepartment, required_text};
use crate::repo::{DepartmentRepo, EmployeeRepo};
use crate::rules::CompanyContext;
use aai_core::EventKind;
use aai_core::id::{CompanyId, DepartmentId, EmployeeId};
use serde_json::json;
use sqlx::SqliteConnection;

/// Department names are unique within a company, ignoring case.
fn ensure_name_free(
    ctx: &CompanyContext,
    name: &str,
    except: Option<DepartmentId>,
) -> OrgResult<()> {
    let taken = ctx
        .departments
        .iter()
        .any(|d| Some(d.id) != except && d.name.to_lowercase() == name.to_lowercase());
    if taken {
        return Err(OrgError::Conflict(format!(
            "company \"{}\" already has a department named \"{name}\"",
            ctx.company.name
        )));
    }
    Ok(())
}

/// Validate, insert and add to the context. Shared with template instantiation.
pub(crate) async fn create_department_in(
    conn: &mut SqliteConnection,
    ctx: &mut CompanyContext,
    input: NewDepartment,
) -> OrgResult<Department> {
    let name = required_text("department name", &input.name)?;
    ensure_name_free(ctx, &name, None)?;
    if let Some(parent) = input.parent_id {
        ctx.department(parent)?;
    }
    let now = crate::now();
    let department = Department {
        id: DepartmentId::new(),
        company_id: ctx.company.id,
        parent_id: input.parent_id,
        name,
        description: input.description.trim().to_string(),
        head_id: None,
        created_at: now,
        updated_at: now,
    };
    DepartmentRepo::insert(conn, &department).await?;
    ctx.departments.push(department.clone());
    Ok(department)
}

/// Appoint (or clear) the head of a department and persist it.
pub(crate) async fn set_head_in(
    conn: &mut SqliteConnection,
    ctx: &mut CompanyContext,
    department: DepartmentId,
    head: Option<EmployeeId>,
) -> OrgResult<Department> {
    if let Some(head_id) = head {
        let Some(employee) = ctx.roster.get(head_id) else {
            return Err(OrgError::Invalid(format!(
                "employee {head_id} does not work for \"{}\"; a department head must be an employee of the company",
                ctx.company.name
            )));
        };
        if !employee.is_employed() {
            return Err(OrgError::Conflict(format!(
                "{} is retired and cannot head a department",
                employee.name
            )));
        }
        if !employee.role_kind.can_manage() {
            return Err(OrgError::Invalid(format!(
                "{} is a {} and cannot head a department",
                employee.name, employee.role_kind
            )));
        }
    }
    let mut updated = ctx.department(department)?.clone();
    updated.head_id = head;
    updated.updated_at = crate::now();
    DepartmentRepo::update(conn, &updated).await?;
    if let Some(slot) = ctx.departments.iter_mut().find(|d| d.id == department) {
        *slot = updated.clone();
    }
    Ok(updated)
}

impl OrgService {
    pub async fn create_department(&self, input: NewDepartment) -> OrgResult<Department> {
        let mut tx = self.begin().await?;
        let mut ctx = load_context(&mut tx, input.company_id).await?;
        let department = create_department_in(&mut tx, &mut ctx, input).await?;
        tx.commit().await?;
        self.emit(
            EventKind::DepartmentCreated,
            format!("Created department \"{}\" in \"{}\"", department.name, ctx.company.name),
            json!({ "company_id": ctx.company.id, "department_id": department.id, "parent_id": department.parent_id }),
        );
        Ok(department)
    }

    pub async fn rename_department(&self, id: DepartmentId, name: &str) -> OrgResult<Department> {
        let mut tx = self.begin().await?;
        let ctx = load_context_of_department(&mut tx, id).await?;
        let name = required_text("department name", name)?;
        ensure_name_free(&ctx, &name, Some(id))?;
        let mut department = ctx.department(id)?.clone();
        if department.name == name {
            return Ok(department);
        }
        let old = std::mem::replace(&mut department.name, name);
        department.updated_at = crate::now();
        DepartmentRepo::update(&mut tx, &department).await?;
        tx.commit().await?;
        self.emit(
            EventKind::CompanyUpdated,
            format!(
                "Renamed department \"{old}\" to \"{}\" in \"{}\"",
                department.name, ctx.company.name
            ),
            json!({
                "company_id": ctx.company.id,
                "department_id": id,
                "change": "department_renamed",
                "from": old,
                "to": department.name,
            }),
        );
        Ok(department)
    }

    /// Appoint the head of a department, or clear it with `None`. The head must
    /// be a non-retired CEO, director or manager of the same company.
    pub async fn set_department_head(
        &self,
        id: DepartmentId,
        head: Option<EmployeeId>,
    ) -> OrgResult<Department> {
        let mut tx = self.begin().await?;
        let mut ctx = load_context_of_department(&mut tx, id).await?;
        let department = set_head_in(&mut tx, &mut ctx, id, head).await?;
        tx.commit().await?;
        let summary = match head.and_then(|h| ctx.roster.get(h)) {
            Some(e) => format!("{} now heads department \"{}\"", e.name, department.name),
            None => format!("Department \"{}\" no longer has a head", department.name),
        };
        self.emit(
            EventKind::CompanyUpdated,
            summary,
            json!({
                "company_id": ctx.company.id,
                "department_id": id,
                "change": "department_head_changed",
                "head_id": head,
            }),
        );
        Ok(department)
    }

    /// Delete a department. It must have no (non-retired) employees left; its
    /// sub-departments move up to its parent and dotted-line references to it
    /// are removed from employee profiles.
    pub async fn delete_department(&self, id: DepartmentId) -> OrgResult<()> {
        let mut tx = self.begin().await?;
        let ctx = load_context_of_department(&mut tx, id).await?;
        let department = ctx.department(id)?.clone();
        let staffed = ctx.roster.department_headcount(id);
        if staffed > 0 {
            return Err(OrgError::Conflict(format!(
                "department \"{}\" still has {staffed} employee(s); move or retire them first",
                department.name
            )));
        }
        let now = crate::now();
        for child in ctx.departments.iter().filter(|d| d.parent_id == Some(id)) {
            let mut child = child.clone();
            child.parent_id = department.parent_id;
            child.updated_at = now;
            DepartmentRepo::update(&mut tx, &child).await?;
        }
        for employee in ctx
            .roster
            .all()
            .iter()
            .filter(|e| e.profile.dotted_line_departments.contains(&id))
        {
            let mut employee = employee.clone();
            employee
                .profile
                .dotted_line_departments
                .retain(|d| *d != id);
            employee.updated_at = now;
            EmployeeRepo::update(&mut tx, &employee).await?;
        }
        DepartmentRepo::delete(&mut tx, id).await?;
        tx.commit().await?;
        self.emit(
            EventKind::DepartmentDeleted,
            format!(
                "Deleted department \"{}\" from \"{}\"",
                department.name, ctx.company.name
            ),
            json!({ "company_id": ctx.company.id, "department_id": id, "name": department.name }),
        );
        Ok(())
    }

    pub async fn get_department(&self, id: DepartmentId) -> OrgResult<Department> {
        let mut conn = self.conn().await?;
        DepartmentRepo::get(&mut conn, id)
            .await?
            .ok_or(OrgError::DepartmentNotFound(id))
    }

    /// Departments of a company in creation order.
    pub async fn list_departments(&self, company: CompanyId) -> OrgResult<Vec<Department>> {
        let mut conn = self.conn().await?;
        Ok(load_context(&mut conn, company).await?.departments)
    }
}
