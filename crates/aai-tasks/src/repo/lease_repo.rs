use super::{parse_enum, parse_id, parse_opt_id};
use crate::overlap::{Lease, LeaseKind, LeaseScope};
use aai_core::id::{CompanyId, RunId, TaskId};
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};

/// Work leases (migration 0073). Row mapping only; the rules are in
/// [`crate::overlap::WorkLeases`].
#[derive(Clone)]
pub struct LeaseRepo {
    pool: SqlitePool,
}

fn row_to_lease(r: &SqliteRow) -> Result<Lease, StorageError> {
    Ok(Lease {
        task: parse_id(&r.try_get::<String, _>("task_id")?, "task")?,
        company: parse_id(&r.try_get::<String, _>("company_id")?, "company")?,
        run: parse_opt_id(r.try_get("run_id")?, "run")?,
        scope: parse_enum(&r.try_get::<String, _>("scope")?)?,
        path: r.try_get("path")?,
        kind: parse_enum(&r.try_get::<String, _>("kind")?)?,
        acquired_at: parse_ts(&r.try_get::<String, _>("acquired_at")?)?,
        expires_at: parse_ts(&r.try_get::<String, _>("expires_at")?)?,
    })
}

impl LeaseRepo {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Insert or refresh one lease. A `written` lease is never turned back
    /// into a `predicted` one; the run id and expiry are always refreshed.
    #[allow(clippy::too_many_arguments)]
    pub async fn upsert(
        &self,
        company: CompanyId,
        task: TaskId,
        run: Option<RunId>,
        scope: LeaseScope,
        path: &str,
        kind: LeaseKind,
        now: DateTime<Utc>,
        expires_at: DateTime<Utc>,
    ) -> Result<(), StorageError> {
        sqlx::query(
            "INSERT INTO work_leases (task_id, company_id, run_id, scope, path, kind, acquired_at, expires_at)
             VALUES (?,?,?,?,?,?,?,?)
             ON CONFLICT(task_id, scope, path) DO UPDATE SET
               run_id = COALESCE(excluded.run_id, run_id),
               kind = CASE WHEN kind = 'written' THEN 'written' ELSE excluded.kind END,
               expires_at = excluded.expires_at",
        )
        .bind(task.to_string())
        .bind(company.to_string())
        .bind(run.map(|r| r.to_string()))
        .bind(scope.as_str())
        .bind(path)
        .bind(kind.as_str())
        .bind(ts(now))
        .bind(ts(expires_at))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Push every lease of the task out to `expires_at`. Returns how many.
    pub async fn renew(
        &self,
        task: TaskId,
        expires_at: DateTime<Utc>,
    ) -> Result<u64, StorageError> {
        let done = sqlx::query("UPDATE work_leases SET expires_at=? WHERE task_id=?")
            .bind(ts(expires_at))
            .bind(task.to_string())
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected())
    }

    pub async fn delete_task(&self, task: TaskId) -> Result<u64, StorageError> {
        let done = sqlx::query("DELETE FROM work_leases WHERE task_id=?")
            .bind(task.to_string())
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected())
    }

    /// Every task holding a lease, expired or not.
    pub async fn task_ids(&self) -> Result<Vec<TaskId>, StorageError> {
        let rows = sqlx::query("SELECT DISTINCT task_id FROM work_leases")
            .fetch_all(&self.pool)
            .await?;
        rows.iter()
            .map(|r| parse_id(&r.try_get::<String, _>("task_id")?, "task"))
            .collect()
    }

    /// Remove leases that expired at or before `now`.
    pub async fn delete_expired(&self, now: DateTime<Utc>) -> Result<u64, StorageError> {
        // Timestamps are fixed-width RFC 3339 UTC strings, so text order is time order.
        let done = sqlx::query("DELETE FROM work_leases WHERE expires_at <= ?")
            .bind(ts(now))
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected())
    }

    /// Leases of the company still valid after `now`, by path then task.
    pub async fn live(
        &self,
        company: CompanyId,
        now: DateTime<Utc>,
    ) -> Result<Vec<Lease>, StorageError> {
        let rows = sqlx::query(
            "SELECT task_id, company_id, run_id, scope, path, kind, acquired_at, expires_at
             FROM work_leases WHERE company_id=? AND expires_at > ?
             ORDER BY scope, path, task_id",
        )
        .bind(company.to_string())
        .bind(ts(now))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(row_to_lease).collect()
    }
}
