//! Keeping the snapshot store bounded.

use crate::Undo;
use crate::db;
use crate::error::{UndoError, UndoResult};
use crate::types::{PruneReport, Retention};
use aai_core::id::RunId;
use aai_storage::{sqlx, ts};
use chrono::{DateTime, Duration, Utc};

impl Undo {
    /// Mark a run's snapshots as kept (never pruned) or release them.
    pub async fn set_kept(&self, run_id: RunId, kept: bool) -> UndoResult<()> {
        let n = sqlx::query(db::SET_KEPT)
            .bind(i64::from(kept))
            .bind(run_id.to_string())
            .execute(&self.pool)
            .await?
            .rows_affected();
        if n == 0 {
            return Err(UndoError::NotFound(format!("run {run_id}")));
        }
        Ok(())
    }

    /// Drop runs older than `max_age_days`, then the oldest runs until the
    /// referenced snapshots fit in `max_total_bytes`, then every snapshot no
    /// longer referenced. Kept runs are never dropped, so they may leave the
    /// store above the cap. `now` is passed in for testability.
    ///
    /// Runs in one `BEGIN IMMEDIATE` transaction; blob files are deleted
    /// before it commits so a concurrent snapshot (which stores its blob in
    /// its own write transaction) cannot be left pointing at a deleted file.
    pub async fn prune(&self, policy: Retention, now: DateTime<Utc>) -> UndoResult<PruneReport> {
        let mut report = PruneReport::default();
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;

        if let Some(days) = policy.max_age_days {
            let cutoff = ts(now - Duration::days(i64::from(days)));
            let expired: Vec<String> = sqlx::query_scalar(db::EXPIRED_RUNS)
                .bind(&cutoff)
                .fetch_all(&mut *tx)
                .await?;
            for run in expired {
                sqlx::query(db::DELETE_RUN)
                    .bind(&run)
                    .execute(&mut *tx)
                    .await?;
                report.runs_removed.push(db::parse_run_id(&run)?);
            }
        }

        if let Some(cap) = policy.max_total_bytes {
            loop {
                let total: i64 = sqlx::query_scalar(db::REFERENCED_BYTES)
                    .fetch_one(&mut *tx)
                    .await?;
                let total = u64::try_from(total)
                    .map_err(|_| UndoError::Corrupt(format!("total size {total}")))?;
                if total <= cap {
                    break;
                }
                let oldest: Option<String> = sqlx::query_scalar(db::OLDEST_UNKEPT_RUN)
                    .fetch_optional(&mut *tx)
                    .await?;
                let Some(run) = oldest else { break };
                sqlx::query(db::DELETE_RUN)
                    .bind(&run)
                    .execute(&mut *tx)
                    .await?;
                report.runs_removed.push(db::parse_run_id(&run)?);
            }
        }

        let unreferenced: Vec<(String, i64)> = sqlx::query_as(db::UNREFERENCED_BLOBS)
            .fetch_all(&mut *tx)
            .await?;
        for (hash, size) in unreferenced {
            self.store.remove(&hash)?;
            sqlx::query(db::DELETE_BLOB)
                .bind(&hash)
                .execute(&mut *tx)
                .await?;
            report.blobs_removed += 1;
            report.bytes_freed += u64::try_from(size)
                .map_err(|_| UndoError::Corrupt(format!("blob {hash} has size {size}")))?;
        }
        let remaining: i64 = sqlx::query_scalar(db::REFERENCED_BYTES)
            .fetch_one(&mut *tx)
            .await?;
        report.bytes_remaining = u64::try_from(remaining)
            .map_err(|_| UndoError::Corrupt(format!("total size {remaining}")))?;
        tx.commit().await?;
        Ok(report)
    }

    /// Size of a stored snapshot, if the store holds it.
    pub async fn blob_size(&self, hash: &str) -> UndoResult<Option<u64>> {
        let size: Option<i64> = sqlx::query_scalar(db::BLOB_SIZE)
            .bind(hash)
            .fetch_optional(&self.pool)
            .await?;
        size.map(|s| u64::try_from(s).map_err(|_| UndoError::Corrupt(format!("blob size {s}"))))
            .transpose()
    }
}
