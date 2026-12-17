use super::{parse_enum, parse_id};
use crate::ids::LinkId;
use crate::links::{DependencyOverride, TaskLink};
use aai_core::id::{CompanyId, TaskId};
use aai_storage::{StorageError, parse_ts, ts};
use sqlx::{Row, SqlitePool};

/// Task links and dependency overrides.
#[derive(Clone)]
pub struct LinkRepo {
    pool: SqlitePool,
}

impl LinkRepo {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Returns whether the link was newly inserted (false if the task
    /// already holds this `(kind, reference)`).
    pub async fn insert_link(&self, l: &TaskLink) -> Result<bool, StorageError> {
        let r = sqlx::query(
            "INSERT OR IGNORE INTO task_links (id, task_id, kind, reference, title, added_by, created_at)
             VALUES (?,?,?,?,?,?,?)",
        )
        .bind(l.id.to_string())
        .bind(l.task.to_string())
        .bind(l.kind.as_str())
        .bind(&l.reference)
        .bind(&l.title)
        .bind(serde_json::to_string(&l.added_by)?)
        .bind(ts(l.created_at))
        .execute(&self.pool)
        .await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn get_link(&self, id: LinkId) -> Result<Option<TaskLink>, StorageError> {
        let row = sqlx::query(
            "SELECT id, task_id, kind, reference, title, added_by, created_at FROM task_links WHERE id=?",
        )
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(|r| link_from_row(&r)).transpose()
    }

    /// Returns whether the link existed.
    pub async fn delete_link(&self, id: LinkId) -> Result<bool, StorageError> {
        let r = sqlx::query("DELETE FROM task_links WHERE id=?")
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    /// A task's links, oldest first.
    pub async fn links_of(&self, task: TaskId) -> Result<Vec<TaskLink>, StorageError> {
        let rows = sqlx::query(
            "SELECT id, task_id, kind, reference, title, added_by, created_at FROM task_links
             WHERE task_id=? ORDER BY created_at, id",
        )
        .bind(task.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(link_from_row).collect()
    }

    /// Record (or replace) an override for an existing dependency edge.
    pub async fn upsert_override(&self, o: &DependencyOverride) -> Result<(), StorageError> {
        sqlx::query(
            "INSERT INTO task_dependency_overrides (task_id, depends_on_id, actor, justification, created_at)
             VALUES (?,?,?,?,?)
             ON CONFLICT(task_id, depends_on_id) DO UPDATE SET
                actor = excluded.actor, justification = excluded.justification, created_at = excluded.created_at",
        )
        .bind(o.task.to_string())
        .bind(o.depends_on.to_string())
        .bind(serde_json::to_string(&o.actor)?)
        .bind(&o.justification)
        .bind(ts(o.created_at))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Returns whether the override existed.
    pub async fn delete_override(
        &self,
        task: TaskId,
        depends_on: TaskId,
    ) -> Result<bool, StorageError> {
        let r = sqlx::query(
            "DELETE FROM task_dependency_overrides WHERE task_id=? AND depends_on_id=?",
        )
        .bind(task.to_string())
        .bind(depends_on.to_string())
        .execute(&self.pool)
        .await?;
        Ok(r.rows_affected() > 0)
    }

    /// The overrides recorded on a task's dependencies.
    pub async fn overrides_of(
        &self,
        task: TaskId,
    ) -> Result<Vec<DependencyOverride>, StorageError> {
        let rows = sqlx::query(
            "SELECT task_id, depends_on_id, actor, justification, created_at
             FROM task_dependency_overrides WHERE task_id=? ORDER BY created_at, depends_on_id",
        )
        .bind(task.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(override_from_row).collect()
    }

    /// Every override among a company's tasks.
    pub async fn overrides_for_company(
        &self,
        company: CompanyId,
    ) -> Result<Vec<DependencyOverride>, StorageError> {
        let rows = sqlx::query(
            "SELECT o.task_id, o.depends_on_id, o.actor, o.justification, o.created_at
             FROM task_dependency_overrides o JOIN tasks t ON t.id = o.task_id
             WHERE t.company_id=? ORDER BY o.created_at, o.task_id, o.depends_on_id",
        )
        .bind(company.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(override_from_row).collect()
    }
}

fn link_from_row(r: &sqlx::sqlite::SqliteRow) -> Result<TaskLink, StorageError> {
    Ok(TaskLink {
        id: parse_id(r.get("id"), "link")?,
        task: parse_id(r.get("task_id"), "task")?,
        kind: parse_enum(r.get("kind"))?,
        reference: r.get("reference"),
        title: r.get("title"),
        added_by: serde_json::from_str(r.get("added_by"))?,
        created_at: parse_ts(r.get("created_at"))?,
    })
}

fn override_from_row(r: &sqlx::sqlite::SqliteRow) -> Result<DependencyOverride, StorageError> {
    Ok(DependencyOverride {
        task: parse_id(r.get("task_id"), "task")?,
        depends_on: parse_id(r.get("depends_on_id"), "task")?,
        actor: serde_json::from_str(r.get("actor"))?,
        justification: r.get("justification"),
        created_at: parse_ts(r.get("created_at"))?,
    })
}
