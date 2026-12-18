//! The organisational facts the communication platform needs but does not own.
//!
//! `aai-comms` deliberately does not depend on the organisation crate. The
//! application layer implements [`Directory`] on top of it and hands the
//! implementation to [`crate::CommsService`].

use crate::error::CommsResult;
use aai_core::id::{CompanyId, DepartmentId, EmployeeId, TaskId};
use async_trait::async_trait;

#[async_trait]
pub trait Directory: Send + Sync {
    /// The employee's direct manager, or `None` at the top of the hierarchy
    /// (escalations from there go to the owner).
    async fn manager_of(&self, employee: EmployeeId) -> CommsResult<Option<EmployeeId>>;

    /// Whether the employee may post in the company announcements channel
    /// (CEO-level). The owner may always announce and is not asked about here.
    async fn can_announce(&self, employee: EmployeeId, company: CompanyId) -> CommsResult<bool>;

    /// Current members of a department, used to populate department channels.
    async fn department_members(&self, department: DepartmentId) -> CommsResult<Vec<EmployeeId>>;

    /// Human-readable name used when rendering discussions for agent context.
    /// `None` falls back to a shortened id.
    async fn display_name(&self, employee: EmployeeId) -> CommsResult<Option<String>>;

    /// The company an employee belongs to. Used to keep task discussions
    /// inside their company. The default answers `None` ("this directory does
    /// not know"); the service then falls back to the shared `employees`
    /// table, and an employee whose company is still unknown is refused.
    async fn employee_company(&self, employee: EmployeeId) -> CommsResult<Option<CompanyId>> {
        let _ = employee;
        Ok(None)
    }

    /// The company a task belongs to. Same default and fallback as
    /// [`Self::employee_company`], over the shared `tasks` table.
    async fn task_company(&self, task: TaskId) -> CommsResult<Option<CompanyId>> {
        let _ = task;
        Ok(None)
    }
}
