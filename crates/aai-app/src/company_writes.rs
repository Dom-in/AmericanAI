//! Changes to one company's tasks, projects and work, limited to the
//! companies a user may change. The counterpart of `company_scope` for
//! writes: [`AppCore::changing`] finds the company of the thing, refuses and
//! audits when the role or the company scope does not allow the change, and
//! otherwise hands back the core to make it with.
//!
//! The task engine itself acts as the owner and still applies its own rules
//! (it refuses, for example, an assignee of another company). Work the
//! application starts on its own (automations, resumes, overlap holds) does
//! not come through here.

use crate::AppCore;
use aai_core::CoreResult;
use aai_core::id::{CompanyId, ProjectId, RunId, TaskId};
use aai_security::{Action, Actor, Resource};
use aai_tasks::{ColumnKey, TaskStatus};

/// What a user asks to change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// A new task in the company.
    NewTask(CompanyId),
    /// The task itself, its assignee, dependencies, status or work.
    Task(TaskId),
    CancelTask(TaskId),
    /// A new project in the company.
    NewProject(CompanyId),
    /// The project, its status or milestones.
    Project(ProjectId),
    /// Stop a run at work.
    Run(RunId),
    /// Work in every company at once.
    EveryCompany,
}

impl Change {
    /// Moving `task` to `status`.
    pub fn status(task: TaskId, status: TaskStatus) -> Self {
        match status {
            TaskStatus::Cancelled => Self::CancelTask(task),
            _ => Self::Task(task),
        }
    }

    /// Moving `task` to a board column.
    pub fn column(task: TaskId, column: &ColumnKey) -> Self {
        match column {
            ColumnKey::Core(status) => Self::status(task, *status),
            ColumnKey::Phase(_) | ColumnKey::Custom(_) => Self::Task(task),
        }
    }
}

impl AppCore {
    /// Authorise `actor` to make `change` and return the core to make it
    /// with. Nothing has changed when it is refused; the refusal is audited
    /// by the security service and does not name the company.
    pub async fn changing(&self, actor: &Actor, change: Change) -> CoreResult<&AppCore> {
        let within = |company| Resource::Task {
            company,
            task: None,
        };
        let (action, resource) = match change {
            Change::NewTask(c) => (Action::TaskCreate, within(c)),
            Change::NewProject(c) => (Action::TaskUpdate, within(c)),
            Change::Task(t) | Change::CancelTask(t) => {
                let resource = Resource::Task {
                    company: self.tasks.get_task(t).await?.company,
                    task: Some(t),
                };
                let action = match change {
                    Change::CancelTask(_) => Action::TaskCancel,
                    _ => Action::TaskUpdate,
                };
                (action, resource)
            }
            Change::Project(p) => {
                let company = self.tasks.get_project(p).await?.company;
                (Action::TaskUpdate, within(company))
            }
            Change::Run(id) => {
                let run = self.engine.store().get(id).await?;
                self.require_run(actor, Action::TaskUpdate, run.id, run.employee_id)
                    .await?;
                return Ok(self);
            }
            Change::EveryCompany => (Action::TaskUpdate, Resource::App),
        };
        self.security.require(actor, action, &resource).await?;
        Ok(self)
    }
}
