//! Rebase-task claims: the deduplication behind "one PR never gets several
//! open rebase tasks". A claim row is written in a `BEGIN IMMEDIATE`
//! transaction before the task is created (the partial unique index on open
//! rows is the lock), and the task id is attached afterwards.

use super::{Store, parse_id};
use crate::error::SyncResult;
use aai_core::id::{EmployeeId, TaskId};
use aai_git::RepositoryId;
use aai_storage::{parse_ts, ts};
use chrono::{DateTime, Utc};
use sqlx::Row;

/// An open claim on a branch.
#[derive(Debug, Clone)]
pub(crate) struct OpenClaim {
    pub id: uuid::Uuid,
    /// `None` while the task is still being created (or creation crashed).
    pub task_id: Option<TaskId>,
    pub created_at: DateTime<Utc>,
}

pub(crate) enum ClaimResult {
    /// Nobody holds the branch: a claim was written; create the task.
    Claimed(uuid::Uuid),
    Existing(OpenClaim),
}

pub(crate) struct NewClaim<'a> {
    pub repo: RepositoryId,
    pub branch: &'a str,
    pub pr_number: Option<u64>,
    pub employee: EmployeeId,
    pub base_sha: &'a str,
    pub reason: &'a str,
}

impl Store {
    pub(crate) async fn claim_rebase_task(
        &self,
        c: &NewClaim<'_>,
        at: DateTime<Utc>,
    ) -> SyncResult<ClaimResult> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query(
            "SELECT id, task_id, created_at FROM repo_sync_rebase_tasks
             WHERE repository_id=? AND branch=? AND closed_at IS NULL",
        )
        .bind(c.repo.to_string())
        .bind(c.branch)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(r) = row {
            let id: String = r.try_get("id")?;
            let task: Option<String> = r.try_get("task_id")?;
            let created: String = r.try_get("created_at")?;
            tx.commit().await?;
            return Ok(ClaimResult::Existing(OpenClaim {
                id: parse_id("rebase claim", &id)?,
                task_id: task.map(|t| parse_id("task", &t)).transpose()?,
                created_at: parse_ts(&created)?,
            }));
        }
        let id = uuid::Uuid::now_v7();
        sqlx::query(
            "INSERT INTO repo_sync_rebase_tasks (id, repository_id, branch, pr_number, employee_id, task_id, base_sha, reason, created_at)
             VALUES (?,?,?,?,?,NULL,?,?,?)",
        )
        .bind(id.to_string())
        .bind(c.repo.to_string())
        .bind(c.branch)
        .bind(c.pr_number.map(|n| i64::try_from(n).unwrap_or(i64::MAX)))
        .bind(c.employee.to_string())
        .bind(c.base_sha)
        .bind(c.reason)
        .bind(ts(at))
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(ClaimResult::Claimed(id))
    }

    pub(crate) async fn attach_task(&self, claim: uuid::Uuid, task: TaskId) -> SyncResult<()> {
        sqlx::query("UPDATE repo_sync_rebase_tasks SET task_id=? WHERE id=?")
            .bind(task.to_string())
            .bind(claim.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Drop a claim whose task could not be created, so the next sync retries.
    pub(crate) async fn release_claim(&self, claim: uuid::Uuid) -> SyncResult<()> {
        sqlx::query("DELETE FROM repo_sync_rebase_tasks WHERE id=? AND task_id IS NULL")
            .bind(claim.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Close a claim (its task finished, or the claim was abandoned).
    pub(crate) async fn close_claim(&self, claim: uuid::Uuid, at: DateTime<Utc>) -> SyncResult<()> {
        sqlx::query(
            "UPDATE repo_sync_rebase_tasks SET closed_at=? WHERE id=? AND closed_at IS NULL",
        )
        .bind(ts(at))
        .bind(claim.to_string())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub(crate) async fn open_rebase_tasks(&self, repo: RepositoryId) -> SyncResult<u32> {
        let n: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM repo_sync_rebase_tasks WHERE repository_id=? AND closed_at IS NULL",
        )
        .bind(repo.to_string())
        .fetch_one(&self.pool)
        .await?;
        Ok(u32::try_from(n).unwrap_or(u32::MAX))
    }
}
