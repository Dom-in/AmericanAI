//! Sync history and push leases.

use super::{Store, parse_id};
use crate::error::{SyncError, SyncResult};
use crate::model::UpdateStrategy;
use crate::outcome::{BranchOutcome, Outcome, SyncRun, Trigger};
use aai_git::RepositoryId;
use aai_storage::{parse_ts, ts};
use chrono::{DateTime, Utc};
use sqlx::Row;

impl Store {
    /// Record a finished run with its per-branch outcomes, atomically.
    pub(crate) async fn insert_run(&self, run: &SyncRun) -> SyncResult<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query(
            "INSERT INTO repo_sync_runs (id, repository_id, trigger, base_branch, base_sha, strategy, settings, started_at, finished_at)
             VALUES (?,?,?,?,?,?,?,?,?)",
        )
        .bind(run.id.to_string())
        .bind(run.repository_id.to_string())
        .bind(run.trigger.as_str())
        .bind(&run.base_branch)
        .bind(&run.base_sha)
        .bind(run.strategy.as_str())
        .bind(serde_json::to_string(&run.settings)?)
        .bind(ts(run.started_at))
        .bind(ts(run.finished_at))
        .execute(&mut *tx)
        .await?;
        for (seq, o) in run.outcomes.iter().enumerate() {
            sqlx::query(
                "INSERT INTO repo_sync_outcomes (run_id, seq, branch, pr_number, employee_id, worktree_id, kind, detail)
                 VALUES (?,?,?,?,?,?,?,?)",
            )
            .bind(run.id.to_string())
            .bind(i64::try_from(seq).unwrap_or(i64::MAX))
            .bind(&o.branch)
            .bind(o.pr_number.map(|n| i64::try_from(n).unwrap_or(i64::MAX)))
            .bind(o.employee_id.map(|e| e.to_string()))
            .bind(o.worktree_id.map(|w| w.to_string()))
            .bind(o.outcome.kind())
            .bind(serde_json::to_string(&o.outcome)?)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Newest first, at most `limit` runs.
    pub(crate) async fn history(&self, repo: RepositoryId, limit: u32) -> SyncResult<Vec<SyncRun>> {
        let rows = sqlx::query(
            "SELECT id, trigger, base_branch, base_sha, strategy, settings, started_at, finished_at
             FROM repo_sync_runs WHERE repository_id=? ORDER BY started_at DESC, id DESC LIMIT ?",
        )
        .bind(repo.to_string())
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await?;
        let mut runs = Vec::with_capacity(rows.len());
        for r in rows {
            let id: String = r.try_get("id")?;
            let trigger: String = r.try_get("trigger")?;
            let strategy: String = r.try_get("strategy")?;
            let settings: String = r.try_get("settings")?;
            runs.push(SyncRun {
                id: parse_id("sync run", &id)?,
                repository_id: repo,
                trigger: match trigger.as_str() {
                    "schedule" => Trigger::Schedule,
                    "manual" => Trigger::Manual,
                    other => return Err(SyncError::invalid(format!("stored trigger {other:?}"))),
                },
                base_branch: r.try_get("base_branch")?,
                base_sha: r.try_get("base_sha")?,
                strategy: UpdateStrategy::parse(&strategy)?,
                settings: serde_json::from_str(&settings)?,
                started_at: parse_ts(&r.try_get::<String, _>("started_at")?)?,
                finished_at: parse_ts(&r.try_get::<String, _>("finished_at")?)?,
                outcomes: self.outcomes(&id).await?,
            });
        }
        Ok(runs)
    }

    async fn outcomes(&self, run_id: &str) -> SyncResult<Vec<BranchOutcome>> {
        let rows = sqlx::query(
            "SELECT branch, pr_number, employee_id, worktree_id, detail FROM repo_sync_outcomes
             WHERE run_id=? ORDER BY seq",
        )
        .bind(run_id)
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| {
                let pr: Option<i64> = r.try_get("pr_number")?;
                let employee: Option<String> = r.try_get("employee_id")?;
                let worktree: Option<String> = r.try_get("worktree_id")?;
                let detail: String = r.try_get("detail")?;
                Ok(BranchOutcome {
                    branch: r.try_get("branch")?,
                    pr_number: pr.and_then(|n| u64::try_from(n).ok()),
                    employee_id: employee.map(|e| parse_id("employee", &e)).transpose()?,
                    worktree_id: worktree.map(|w| parse_id("worktree", &w)).transpose()?,
                    outcome: serde_json::from_str::<Outcome>(&detail)?,
                })
            })
            .collect()
    }

    /// The head this crate last pushed to `branch`.
    pub(crate) async fn lease(
        &self,
        repo: RepositoryId,
        branch: &str,
    ) -> SyncResult<Option<String>> {
        Ok(sqlx::query_scalar(
            "SELECT pushed_sha FROM repo_sync_leases WHERE repository_id=? AND branch=?",
        )
        .bind(repo.to_string())
        .bind(branch)
        .fetch_optional(&self.pool)
        .await?)
    }

    pub(crate) async fn put_lease(
        &self,
        repo: RepositoryId,
        branch: &str,
        sha: &str,
        at: DateTime<Utc>,
    ) -> SyncResult<()> {
        sqlx::query(
            "INSERT INTO repo_sync_leases (repository_id, branch, pushed_sha, pushed_at) VALUES (?,?,?,?)
             ON CONFLICT (repository_id, branch) DO UPDATE SET pushed_sha=excluded.pushed_sha, pushed_at=excluded.pushed_at",
        )
        .bind(repo.to_string())
        .bind(branch)
        .bind(sha)
        .bind(ts(at))
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}
