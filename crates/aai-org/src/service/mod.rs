//! [`OrgService`]: the validated, event-emitting API of the organisation subsystem.
//!
//! Every mutating operation follows the same shape:
//!
//! 1. open a write transaction (`BEGIN IMMEDIATE`, so concurrent writers queue
//!    up instead of failing halfway through);
//! 2. load a [`CompanyContext`] snapshot and check the rules against it;
//! 3. write, commit;
//! 4. publish events, only after the commit succeeded.
//!
//! The methods here act with the authority of the human owner. Changes that
//! originate from an AI employee must go through [`crate::recruitment`], which
//! adds authority and approval checks on top.

mod comeback;
mod companies;
mod departments;
mod employees;
mod queries;
mod run_settings;
mod template;

pub use comeback::{Comeback, ComebackObstacle, ComebackPreview};
pub use run_settings::SettingsChange;

pub use template::{InstantiatedCompany, TemplateOptions};

/// Building blocks shared with the recruitment engine.
pub(crate) mod internals {
    pub(crate) use super::departments::set_head_in;
    pub(crate) use super::employees::{hire_in, hired_payload};
    pub(crate) use super::load_context;
}

use crate::error::{OrgError, OrgResult};
use crate::hierarchy::Roster;
use crate::model::Employee;
use crate::recruitment::Recruiter;
use crate::repo::{CompanyRepo, DepartmentRepo, EmployeeRepo};
use crate::rules::CompanyContext;
use aai_core::id::{CompanyId, DepartmentId, EmployeeId};
use aai_core::{Event, EventBus, EventKind};
use aai_storage::Db;
use sqlx::pool::PoolConnection;
use sqlx::{Sqlite, SqliteConnection, Transaction};

/// Entry point to companies, departments, employees and the hierarchy.
/// Cheap to clone: it only holds handles.
#[derive(Clone)]
pub struct OrgService {
    db: Db,
    bus: EventBus,
}

impl OrgService {
    pub fn new(db: Db, bus: EventBus) -> Self {
        Self { db, bus }
    }

    /// The recruitment engine operating on this organisation.
    pub fn recruiter(&self) -> Recruiter {
        Recruiter::new(self.clone())
    }

    /// Start a write transaction. Dropping it without committing rolls back.
    pub(crate) async fn begin(&self) -> OrgResult<Transaction<'static, Sqlite>> {
        Ok(self.db.pool().begin_with("BEGIN IMMEDIATE").await?)
    }

    /// A connection for read-only work.
    pub(crate) async fn conn(&self) -> OrgResult<PoolConnection<Sqlite>> {
        Ok(self.db.pool().acquire().await?)
    }

    pub(crate) fn emit(
        &self,
        kind: EventKind,
        summary: impl Into<String>,
        payload: serde_json::Value,
    ) {
        self.bus.publish(Event::new(kind, summary, payload));
    }
}

/// Load the snapshot of one company, failing if the company does not exist.
pub(crate) async fn load_context(
    conn: &mut SqliteConnection,
    company: CompanyId,
) -> OrgResult<CompanyContext> {
    let company = CompanyRepo::get(conn, company)
        .await?
        .ok_or(OrgError::CompanyNotFound(company))?;
    let departments = DepartmentRepo::list_by_company(conn, company.id).await?;
    let roster = Roster::new(EmployeeRepo::list_by_company(conn, company.id).await?);
    Ok(CompanyContext {
        company,
        departments,
        roster,
    })
}

/// Load the snapshot of the company `employee` belongs to, plus the employee.
pub(crate) async fn load_context_of_employee(
    conn: &mut SqliteConnection,
    employee: EmployeeId,
) -> OrgResult<(CompanyContext, Employee)> {
    let e = EmployeeRepo::get(conn, employee)
        .await?
        .ok_or(OrgError::EmployeeNotFound(employee))?;
    let ctx = load_context(conn, e.company_id).await?;
    Ok((ctx, e))
}

/// Load the snapshot of the company `department` belongs to.
pub(crate) async fn load_context_of_department(
    conn: &mut SqliteConnection,
    department: DepartmentId,
) -> OrgResult<CompanyContext> {
    let d = DepartmentRepo::get(conn, department)
        .await?
        .ok_or(OrgError::DepartmentNotFound(department))?;
    load_context(conn, d.company_id).await
}
