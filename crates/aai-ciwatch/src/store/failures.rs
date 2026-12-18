//! The (PR, head SHA) dedup claim, the attempt counter and flaky records.

use super::{CiStore, opt_ts, parse_id};
use crate::error::{CiError, CiResult};
use crate::model::{FailureSummary, FlakyRecord};
use aai_core::id::TaskId;
use aai_git::RepositoryId;
use aai_storage::{parse_ts, ts};
use chrono::{DateTime, Utc};
use sqlx::Row;

/// What the claim transaction decided for a failed head commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Claim {
    /// Create fix task number `attempt`.
    Task { attempt: u32 },
    /// The attempt cap is reached: tell the owner (once per streak).
    NotifyOwner,
    /// Cap reached and the owner was already told: do nothing.
    Suppressed,
    /// This head commit was already handled.
    AlreadyHandled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailureRow {
    pub head_sha: String,
    pub outcome: String,
    pub attempt: u32,
    pub task_id: Option<TaskId>,
    pub summary: FailureSummary,
    pub flaky: bool,
    pub created_at: DateTime<Utc>,
}

fn failure_from_row(r: &sqlx::sqlite::SqliteRow) -> CiResult<FailureRow> {
    Ok(FailureRow {
        head_sha: r.try_get("head_sha")?,
        outcome: r.try_get("outcome")?,
        attempt: r.try_get::<i64, _>("attempt")? as u32,
        task_id: r
            .try_get::<Option<String>, _>("task_id")?
            .map(|s| parse_id("task", &s))
            .transpose()?,
        summary: serde_json::from_str(r.try_get("summary")?)?,
        flaky: r.try_get("flaky")?,
        created_at: parse_ts(r.try_get("created_at")?)?,
    })
}

const FAILURE_COLS: &str = "head_sha, outcome, attempt, task_id, summary, flaky, created_at";

impl CiStore {
    /// Claim the failure of `summary.head_sha` on a PR, once. Decides between
    /// a fix task (and counts the attempt), telling the owner, or nothing.
    pub async fn claim_failure(
        &self,
        repo: RepositoryId,
        pr: u64,
        max_attempts: u32,
        summary: &FailureSummary,
        now: DateTime<Utc>,
    ) -> CiResult<Claim> {
        let mut tx = self.pool().begin_with("BEGIN IMMEDIATE").await?;
        let exists: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM ci_watch_failures WHERE repository_id=? AND pr_number=? AND head_sha=?",
        )
        .bind(repo.to_string())
        .bind(pr as i64)
        .bind(&summary.head_sha)
        .fetch_optional(&mut *tx)
        .await?;
        if exists.is_some() {
            tx.commit().await?;
            return Ok(Claim::AlreadyHandled);
        }
        let row = sqlx::query(
            "SELECT fix_attempts, owner_notified_at FROM ci_watch_prs WHERE repository_id=? AND pr_number=?",
        )
        .bind(repo.to_string())
        .bind(pr as i64)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| CiError::NotFound(format!("watched PR #{pr}")))?;
        let attempts = row.try_get::<i64, _>("fix_attempts")? as u32;
        let notified: Option<String> = row.try_get("owner_notified_at")?;
        let (claim, outcome, attempt) = if attempts < max_attempts {
            let attempt = attempts + 1;
            sqlx::query(
                "UPDATE ci_watch_prs SET fix_attempts=? WHERE repository_id=? AND pr_number=?",
            )
            .bind(i64::from(attempt))
            .bind(repo.to_string())
            .bind(pr as i64)
            .execute(&mut *tx)
            .await?;
            (Claim::Task { attempt }, "task", attempt)
        } else if notified.is_none() {
            sqlx::query(
                "UPDATE ci_watch_prs SET owner_notified_at=? WHERE repository_id=? AND pr_number=?",
            )
            .bind(ts(now))
            .bind(repo.to_string())
            .bind(pr as i64)
            .execute(&mut *tx)
            .await?;
            (Claim::NotifyOwner, "owner_notified", 0)
        } else {
            (Claim::Suppressed, "suppressed", 0)
        };
        sqlx::query(
            "INSERT INTO ci_watch_failures (repository_id, pr_number, head_sha, outcome, attempt, summary, created_at) VALUES (?,?,?,?,?,?,?)",
        )
        .bind(repo.to_string())
        .bind(pr as i64)
        .bind(&summary.head_sha)
        .bind(outcome)
        .bind(i64::from(attempt))
        .bind(serde_json::to_string(summary)?)
        .bind(ts(now))
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(claim)
    }

    pub async fn attach_task(
        &self,
        repo: RepositoryId,
        pr: u64,
        sha: &str,
        task: TaskId,
    ) -> CiResult<()> {
        sqlx::query("UPDATE ci_watch_failures SET task_id=? WHERE repository_id=? AND pr_number=? AND head_sha=?")
            .bind(task.to_string())
            .bind(repo.to_string())
            .bind(pr as i64)
            .bind(sha)
            .execute(self.pool())
            .await?;
        Ok(())
    }

    /// Undo a claim whose task or notification could not be delivered, so a
    /// later poll tries again and the attempt is not counted.
    pub async fn release_claim(
        &self,
        repo: RepositoryId,
        pr: u64,
        sha: &str,
        claim: Claim,
    ) -> CiResult<()> {
        let mut tx = self.pool().begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query(
            "DELETE FROM ci_watch_failures WHERE repository_id=? AND pr_number=? AND head_sha=?",
        )
        .bind(repo.to_string())
        .bind(pr as i64)
        .bind(sha)
        .execute(&mut *tx)
        .await?;
        match claim {
            Claim::Task { attempt } => {
                sqlx::query("UPDATE ci_watch_prs SET fix_attempts=? WHERE repository_id=? AND pr_number=? AND fix_attempts=?")
                    .bind(i64::from(attempt.saturating_sub(1)))
                    .bind(repo.to_string())
                    .bind(pr as i64)
                    .bind(i64::from(attempt))
                    .execute(&mut *tx)
                    .await?;
            }
            Claim::NotifyOwner => {
                sqlx::query("UPDATE ci_watch_prs SET owner_notified_at=NULL WHERE repository_id=? AND pr_number=?")
                    .bind(repo.to_string())
                    .bind(pr as i64)
                    .execute(&mut *tx)
                    .await?;
            }
            Claim::Suppressed | Claim::AlreadyHandled => {}
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn failure(
        &self,
        repo: RepositoryId,
        pr: u64,
        sha: &str,
    ) -> CiResult<Option<FailureRow>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {FAILURE_COLS} FROM ci_watch_failures WHERE repository_id=? AND pr_number=? AND head_sha=?"
        )))
        .bind(repo.to_string())
        .bind(pr as i64)
        .bind(sha)
        .fetch_optional(self.pool())
        .await?;
        row.as_ref().map(failure_from_row).transpose()
    }

    /// The most recent failure of a PR that produced a fix task.
    pub async fn latest_task(&self, repo: RepositoryId, pr: u64) -> CiResult<Option<FailureRow>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {FAILURE_COLS} FROM ci_watch_failures WHERE repository_id=? AND pr_number=? AND task_id IS NOT NULL
             ORDER BY created_at DESC, attempt DESC LIMIT 1"
        )))
        .bind(repo.to_string())
        .bind(pr as i64)
        .fetch_optional(self.pool())
        .await?;
        row.as_ref().map(failure_from_row).transpose()
    }

    /// Record that the failures of `sha` passed on a re-run.
    pub async fn mark_flaky(
        &self,
        repo: RepositoryId,
        pr: u64,
        summary: &FailureSummary,
        now: DateTime<Utc>,
    ) -> CiResult<()> {
        let mut tx = self.pool().begin_with("BEGIN IMMEDIATE").await?;
        for j in &summary.jobs {
            sqlx::query(
                "INSERT INTO ci_watch_flaky (repository_id, pr_number, head_sha, run_id, job_name, step_name, detected_at)
                 VALUES (?,?,?,?,?,?,?) ON CONFLICT DO NOTHING",
            )
            .bind(repo.to_string())
            .bind(pr as i64)
            .bind(&summary.head_sha)
            .bind(j.run_id as i64)
            .bind(&j.job)
            .bind(&j.step)
            .bind(ts(now))
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query("UPDATE ci_watch_failures SET flaky=1 WHERE repository_id=? AND pr_number=? AND head_sha=?")
            .bind(repo.to_string())
            .bind(pr as i64)
            .bind(&summary.head_sha)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn flaky(&self, repo: RepositoryId, pr: u64) -> CiResult<Vec<FlakyRecord>> {
        let rows = sqlx::query(
            "SELECT head_sha, run_id, job_name, step_name, detected_at FROM ci_watch_flaky
             WHERE repository_id=? AND pr_number=? ORDER BY detected_at, job_name, step_name",
        )
        .bind(repo.to_string())
        .bind(pr as i64)
        .fetch_all(self.pool())
        .await?;
        rows.iter()
            .map(|r| {
                Ok(FlakyRecord {
                    head_sha: r.try_get("head_sha")?,
                    run_id: r.try_get::<i64, _>("run_id")? as u64,
                    job: r.try_get("job_name")?,
                    step: r.try_get("step_name")?,
                    detected_at: opt_ts(Some(r.try_get("detected_at")?))?
                        .ok_or_else(|| CiError::Storage("missing detected_at".into()))?,
                })
            })
            .collect()
    }
}
