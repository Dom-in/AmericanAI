use super::{parse_enum, parse_id};
use crate::overlap::OverlapNotice;
use aai_core::id::{CompanyId, TaskId};
use aai_storage::{StorageError, parse_ts, ts};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, Sqlite, SqlitePool, Transaction};

/// Overlap notices (migration 0076). Row mapping only; the rules are in
/// [`crate::overlap::OverlapNotices`].
#[derive(Clone)]
pub struct NoticeRepo {
    pool: SqlitePool,
}

fn json_list(raw: &str, what: &str) -> Result<Vec<String>, StorageError> {
    serde_json::from_str(raw)
        .map_err(|e| StorageError::Corrupt(format!("overlap notice {what}: {e}")))
}

fn row_to_notice(r: &SqliteRow) -> Result<OverlapNotice, StorageError> {
    Ok(OverlapNotice {
        company_id: parse_id(&r.try_get::<String, _>("company_id")?, "company")?,
        task_id: parse_id(&r.try_get::<String, _>("task_id")?, "task")?,
        other_task_id: parse_id(&r.try_get::<String, _>("other_task_id")?, "task")?,
        other_title: r.try_get("other_title")?,
        kind: parse_enum(&r.try_get::<String, _>("kind")?)?,
        files: json_list(&r.try_get::<String, _>("files")?, "files")?,
        modules: json_list(&r.try_get::<String, _>("modules")?, "modules")?,
        reason: r.try_get("reason")?,
        at: parse_ts(&r.try_get::<String, _>("at")?)?,
    })
}

impl NoticeRepo {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn begin(&self) -> Result<Transaction<'static, Sqlite>, StorageError> {
        Ok(aai_storage::begin_write(&self.pool).await?)
    }

    pub async fn upsert(
        tx: &mut Transaction<'static, Sqlite>,
        n: &OverlapNotice,
    ) -> Result<(), StorageError> {
        let files = serde_json::to_string(&n.files)
            .map_err(|e| StorageError::Corrupt(format!("overlap notice files: {e}")))?;
        let modules = serde_json::to_string(&n.modules)
            .map_err(|e| StorageError::Corrupt(format!("overlap notice modules: {e}")))?;
        sqlx::query(
            "INSERT INTO work_overlap_notices
               (task_id, other_task_id, company_id, kind, other_title, files, modules, reason, at)
             VALUES (?,?,?,?,?,?,?,?,?)
             ON CONFLICT(task_id, other_task_id, kind) DO UPDATE SET
               other_title = excluded.other_title, files = excluded.files,
               modules = excluded.modules, reason = excluded.reason, at = excluded.at",
        )
        .bind(n.task_id.to_string())
        .bind(n.other_task_id.to_string())
        .bind(n.company_id.to_string())
        .bind(n.kind.as_str())
        .bind(&n.other_title)
        .bind(files)
        .bind(modules)
        .bind(&n.reason)
        .bind(ts(n.at))
        .execute(&mut **tx)
        .await?;
        Ok(())
    }

    /// Remove the task's own start-time notices (held, warned).
    pub async fn delete_start(
        tx: &mut Transaction<'static, Sqlite>,
        task: TaskId,
    ) -> Result<u64, StorageError> {
        let done = sqlx::query(
            "DELETE FROM work_overlap_notices WHERE task_id=? AND kind IN ('held','warned')",
        )
        .bind(task.to_string())
        .execute(&mut **tx)
        .await?;
        Ok(done.rows_affected())
    }

    /// Tasks with a `held` notice about `task`.
    pub async fn held_behind(
        tx: &mut Transaction<'static, Sqlite>,
        task: TaskId,
    ) -> Result<Vec<TaskId>, StorageError> {
        let rows = sqlx::query(
            "SELECT DISTINCT task_id FROM work_overlap_notices WHERE other_task_id=? AND kind='held'",
        )
        .bind(task.to_string())
        .fetch_all(&mut **tx)
        .await?;
        rows.iter()
            .map(|r| parse_id(&r.try_get::<String, _>("task_id")?, "task"))
            .collect()
    }

    /// Remove every notice of `task`, and those about it except `held`.
    pub async fn delete_involving(
        tx: &mut Transaction<'static, Sqlite>,
        task: TaskId,
    ) -> Result<u64, StorageError> {
        let id = task.to_string();
        let done =
            sqlx::query("DELETE FROM work_overlap_notices WHERE task_id=? OR (other_task_id=? AND kind<>'held')")
                .bind(&id)
                .bind(&id)
                .execute(&mut **tx)
                .await?;
        Ok(done.rows_affected())
    }

    pub async fn held(&self) -> Result<Vec<OverlapNotice>, StorageError> {
        let rows = sqlx::query(
            "SELECT task_id, other_task_id, company_id, kind, other_title, files, modules, reason, at
             FROM work_overlap_notices WHERE kind='held' ORDER BY task_id, at",
        )
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(row_to_notice).collect()
    }

    pub async fn for_company(
        &self,
        company: CompanyId,
    ) -> Result<Vec<OverlapNotice>, StorageError> {
        let rows = sqlx::query(
            "SELECT task_id, other_task_id, company_id, kind, other_title, files, modules, reason, at
             FROM work_overlap_notices WHERE company_id=? ORDER BY task_id, at",
        )
        .bind(company.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(row_to_notice).collect()
    }
}
