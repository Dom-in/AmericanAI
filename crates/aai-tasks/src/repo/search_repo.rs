use super::parse_id;
use aai_core::id::{CompanyId, TaskId};
use aai_storage::StorageError;
use sqlx::{Row, SqlitePool};

/// Full-text index over task titles and descriptions.
///
/// The index is an FTS5 table kept in sync by triggers on `tasks`, created by
/// migration 0032. Each FTS row's rowid is the task's integer key in
/// `task_search_keys`, so the triggers find a task's row by rowid instead of
/// scanning the index for its `task_id`.
#[derive(Clone)]
pub struct SearchRepo {
    pool: SqlitePool,
}

impl SearchRepo {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Whether the index exists. The migrations create it, so this is
    /// `Ok(true)` on any database they ran on; `Ok(false)` (the caller then
    /// falls back to `LIKE`) only if it was dropped by hand.
    pub async fn ensure_index(&self) -> Result<bool, StorageError> {
        let existing: Option<(String,)> = sqlx::query_as(
            "SELECT name FROM sqlite_master WHERE type='table' AND name='task_search'",
        )
        .fetch_optional(&self.pool)
        .await?;
        if existing.is_none() {
            tracing::warn!("task_search index missing; task search falls back to LIKE");
        }
        Ok(existing.is_some())
    }

    /// Ids of the company's tasks matching an FTS5 expression, best match first.
    /// `expression` must already be a well-formed FTS5 query (see
    /// `service::search::fts_expression`); it is bound, never spliced.
    pub async fn matching(
        &self,
        company: CompanyId,
        expression: &str,
    ) -> Result<Vec<TaskId>, StorageError> {
        let rows = sqlx::query(
            "SELECT task_id FROM task_search
             WHERE task_search MATCH ? AND company_id = ?
             ORDER BY bm25(task_search, 0.0, 0.0, 4.0, 1.0), task_id",
        )
        .bind(expression)
        .bind(company.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| parse_id(r.get("task_id"), "task"))
            .collect()
    }
}
