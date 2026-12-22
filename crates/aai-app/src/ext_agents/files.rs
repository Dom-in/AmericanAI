//! The owner lets an employee change files in their tasks, and work that was
//! held for that goes on.

use super::{PERM_CHANGE_FILES, require_human};
use crate::AppCore;
use aai_core::CoreResult;
use aai_core::id::{EmployeeId, TaskId};
use aai_runtime::{AgentStatus, StopCause};
use aai_security::{Action, Actor, Resource};
use aai_tasks::{TaskFilter, TaskStatus};
use serde_json::json;

impl AppCore {
    /// Allow `employee` to change files: the permission of the same name in
    /// their profile, and in the company's rules when those do not have it.
    /// A person only, authorised as every other permission and audited.
    /// Returns the held tasks that went on.
    pub async fn ext_agent_allow_files(
        &self,
        actor: &Actor,
        employee: EmployeeId,
    ) -> CoreResult<Vec<TaskId>> {
        require_human(actor, "let an employee change files")?;
        let e = self.org.get_employee(employee).await?;
        let company = e.company_id;
        let resource = Resource::Employee {
            company,
            employee: Some(employee),
        };
        let company_allows = self
            .org
            .get_company(company)
            .await?
            .policy
            .allows_tool(PERM_CHANGE_FILES);
        let details = json!({ "grant": PERM_CHANGE_FILES, "granted": true, "company_id": company });
        // Both rights first: nothing is changed when one is missing.
        if !company_allows {
            self.security
                .require(actor, Action::PolicyChange, &Resource::Policy)
                .await?;
        }
        self.security
            .require_and_record(
                actor,
                Action::EmployeeGrantPermissions,
                &resource,
                details.clone(),
            )
            .await?;
        if !company_allows {
            self.security
                .require_and_record(actor, Action::PolicyChange, &Resource::Policy, details)
                .await?;
            self.apply_grant(company, None, PERM_CHANGE_FILES, true)
                .await?;
        }
        self.apply_grant(company, Some(employee), PERM_CHANGE_FILES, true)
            .await?;
        self.start_waiting_for_files(employee).await
    }

    /// Each held task goes through [`AppCore::start_task_work`] with all its
    /// checks. One that cannot start yet keeps its "Keep going" button.
    async fn start_waiting_for_files(&self, employee: EmployeeId) -> CoreResult<Vec<TaskId>> {
        let mut started = Vec::new();
        let filter = TaskFilter::default().with_status(TaskStatus::Blocked);
        for task in self.tasks.list_tasks(&filter).await? {
            if task.assignee != Some(employee) || self.is_task_running(task.id) {
                continue;
            }
            let runs = self.engine.store().list_for_task(task.id).await?;
            let held = runs.last().is_some_and(|r| {
                r.status == AgentStatus::Blocked
                    && r.state.stop_cause == Some(StopCause::FilesNotAllowed)
            });
            if !held {
                continue;
            }
            match self.start_task_work(task.id).await {
                Ok(_) => started.push(task.id),
                Err(e) => {
                    tracing::info!(task = %task.id, error = %e, "a task may change files now but cannot start yet")
                }
            }
        }
        Ok(started)
    }
}
