use super::parse_id;
use aai_core::id::{CompanyId, TaskId};
use aai_storage::StorageError;
use sqlx::{Row, SqlitePool};

/// Edges of the dependency graph: `(task, depends_on)`.
#[derive(Clone)]
pub struct DependencyRepo {
    pool: SqlitePool,
}

impl DependencyRepo {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Returns whether the edge was newly inserted (false if it already existed).
    pub async fn add(&self, task: TaskId, depends_on: TaskId) -> Result<bool, StorageError> {
        let r = sqlx::query(
            "INSERT OR IGNORE INTO task_dependencies (task_id, depends_on_id) VALUES (?, ?)",
        )
        .bind(task.to_string())
        .bind(depends_on.to_string())
        .execute(&self.pool)
        .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Returns whether the edge existed.
    pub async fn remove(&self, task: TaskId, depends_on: TaskId) -> Result<bool, StorageError> {
        let r = sqlx::query("DELETE FROM task_dependencies WHERE task_id=? AND depends_on_id=?")
            .bind(task.to_string())
            .bind(depends_on.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    /// What the task depends on.
    pub async fn dependencies_of(&self, task: TaskId) -> Result<Vec<TaskId>, StorageError> {
        let rows = sqlx::query("SELECT depends_on_id AS id FROM task_dependencies WHERE task_id=? ORDER BY depends_on_id")
            .bind(task.to_string())
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(|r| parse_id(r.get("id"), "task")).collect()
    }

    /// What depends on the task.
    pub async fn dependents_of(&self, task: TaskId) -> Result<Vec<TaskId>, StorageError> {
        let rows = sqlx::query(
            "SELECT task_id AS id FROM task_dependencies WHERE depends_on_id=? ORDER BY task_id",
        )
        .bind(task.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(|r| parse_id(r.get("id"), "task")).collect()
    }

    /// Every edge whose dependent task belongs to the company.
    pub async fn edges_for_company(
        &self,
        company: CompanyId,
    ) -> Result<Vec<(TaskId, TaskId)>, StorageError> {
        let rows = sqlx::query(
            "SELECT d.task_id, d.depends_on_id FROM task_dependencies d
             JOIN tasks t ON t.id = d.task_id
             WHERE t.company_id = ? ORDER BY d.task_id, d.depends_on_id",
        )
        .bind(company.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| {
                Ok((
                    parse_id(r.get("task_id"), "task")?,
                    parse_id(r.get("depends_on_id"), "task")?,
                ))
            })
            .collect()
    }
}
