//! [`RebaseTasks`] over the task engine.

use crate::error::{SyncError, SyncResult};
use crate::guard::{RebaseTaskRequest, RebaseTasks};
use crate::store::parse_id;
use aai_core::id::{CompanyId, TaskId};
use aai_tasks::{Actor, NewTask, Origin, Priority, TaskError, TaskService, TaskStatus};
use async_trait::async_trait;
use sqlx::SqlitePool;

/// Creates rebase tasks as the system, with origin `repo_sync:<repository id>`,
/// assigned to the employee who owns the branch, in that employee's company.
#[derive(Clone)]
pub struct TaskServiceRebaseTasks {
    tasks: TaskService,
    pool: SqlitePool,
}

impl TaskServiceRebaseTasks {
    pub fn new(tasks: TaskService, pool: SqlitePool) -> Self {
        Self { tasks, pool }
    }
}

fn task_err(e: TaskError) -> SyncError {
    SyncError::App(format!("task service: {e}"))
}

#[async_trait]
impl RebaseTasks for TaskServiceRebaseTasks {
    async fn create(&self, request: &RebaseTaskRequest) -> SyncResult<TaskId> {
        let company: Option<String> =
            sqlx::query_scalar("SELECT company_id FROM employees WHERE id=?")
                .bind(request.employee_id.to_string())
                .fetch_optional(&self.pool)
                .await?;
        let company: CompanyId = match company {
            Some(c) => parse_id("company", &c)?,
            None => return Err(SyncError::not_found("employee", request.employee_id)),
        };
        let origin = Origin::new(format!("repo_sync:{}", request.repository_id))
            .map_err(|e| SyncError::invalid(e.to_string()))?;
        let mut new = NewTask::new(company, request.title());
        new.description = request.description();
        new.assignee = Some(request.employee_id);
        new.priority = Priority::High;
        new.status = Some(TaskStatus::Ready);
        let task = self
            .tasks
            .acting_with_origin(Actor::System, origin)
            .create_task(new)
            .await
            .map_err(task_err)?;
        Ok(task.id)
    }

    async fn is_open(&self, task: TaskId) -> SyncResult<bool> {
        match self.tasks.get_task(task).await {
            Ok(t) => Ok(!t.status.is_terminal()),
            // A deleted task no longer holds the branch.
            Err(TaskError::NotFound { .. }) => Ok(false),
            Err(e) => Err(task_err(e)),
        }
    }
}
