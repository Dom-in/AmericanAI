use super::parse_id;
use aai_core::id::{CompanyId, TaskId};
use aai_storage::StorageError;
use sqlx::{Row, SqlitePool};

/// Full-text index over task titles and descriptions.
///
/// The index is an FTS5 table kept in sync by triggers on `tasks`. It is
/// created on first use rather than in a migration, so a SQLite build without
/// FTS5 degrades to substring search instead of failing to open the database.
#[derive(Clone)]
pub struct SearchRepo {
    pool: SqlitePool,
}

const SETUP: [&str; 4] = [
    "CREATE VIRTUAL TABLE task_search USING fts5(
        task_id UNINDEXED, company_id UNINDEXED, title, description,
        tokenize = 'unicode61 remove_diacritics 2')",
    "CREATE TRIGGER task_search_insert AFTER INSERT ON tasks BEGIN
        INSERT INTO task_search (task_id, company_id, title, description)
        VALUES (new.id, new.company_id, new.title, new.description);
     END",
    "CREATE TRIGGER task_search_update AFTER UPDATE OF title, description ON tasks
     WHEN old.title IS NOT new.title OR old.description IS NOT new.description BEGIN
        DELETE FROM task_search WHERE task_id = old.id;
        INSERT INTO task_search (task_id, company_id, title, description)
        VALUES (new.id, new.company_id, new.title, new.description);
     END",
    "CREATE TRIGGER task_search_delete AFTER DELETE ON tasks BEGIN
        DELETE FROM task_search WHERE task_id = old.id;
     END",
];

impl SearchRepo {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Make sure the index exists and is populated. Returns `Ok(false)` when
    /// this SQLite build has no FTS5 (the caller falls back to `LIKE`); any
    /// other failure is an error.
    pub async fn ensure_index(&self) -> Result<bool, StorageError> {
        let mut tx = self.pool.begin().await?;
        let existing: Option<(String,)> = sqlx::query_as(
            "SELECT name FROM sqlite_master WHERE type='table' AND name='task_search'",
        )
        .fetch_optional(&mut *tx)
        .await?;
        if existing.is_some() {
            tx.commit().await?;
            return Ok(true);
        }
        if let Err(e) = sqlx::query(SETUP[0]).execute(&mut *tx).await {
            let message = e.to_string();
            return if message.contains("no such module") {
                tracing::warn!(error = %message, "FTS5 unavailable; task search falls back to LIKE");
                Ok(false)
            } else {
                Err(e.into())
            };
        }
        for statement in &SETUP[1..] {
            sqlx::query(*statement).execute(&mut *tx).await?;
        }
        sqlx::query(
            "INSERT INTO task_search (task_id, company_id, title, description)
             SELECT id, company_id, title, description FROM tasks",
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(true)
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
