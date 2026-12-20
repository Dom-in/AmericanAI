//! Persistence of review-comment checking: settings, poll state per PR, the
//! once-per-comment claim and the task counter (migration 0100).

use super::{CiStore, Claim, opt_ts, parse_id};
use crate::comments::{CommentSettings, PrCommentStatus, ReviewComment, Reviewers};
use crate::error::{CiError, CiResult};
use aai_core::id::{EmployeeId, TaskId};
use aai_git::RepositoryId;
use aai_storage::ts;
use chrono::{DateTime, Utc};
use sqlx::Row;
use std::collections::HashSet;

/// A repository the owner switched this on for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommentRepo {
    pub repository_id: RepositoryId,
    pub max_fix_tasks: u32,
    pub reviewers: Reviewers,
    /// The later of this feature's and the CI watch's back-off.
    pub rate_limited_until: Option<DateTime<Utc>>,
}

/// Poll state of one pull request's comments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommentRow {
    pub repository_id: RepositoryId,
    pub pr_number: u64,
    pub employee_id: EmployeeId,
    pub source_task_id: Option<TaskId>,
    pub pr_etag: Option<String>,
    pub reviews_etag: Option<String>,
    pub comments_etag: Option<String>,
    pub next_check_at: Option<DateTime<Utc>>,
    pub consecutive_errors: u32,
}

impl CiStore {
    async fn stored_comment_settings(
        &self,
        repo: RepositoryId,
    ) -> CiResult<Option<(bool, u32, Reviewers)>> {
        let row = sqlx::query(
            "SELECT enabled, max_fix_tasks, reviewers_json FROM pr_comment_settings WHERE repository_id=?",
        )
        .bind(repo.to_string())
        .fetch_optional(self.pool())
        .await?;
        row.map(|r| {
            Ok((
                r.try_get("enabled")?,
                r.try_get::<i64, _>("max_fix_tasks")? as u32,
                serde_json::from_str(r.try_get("reviewers_json")?)?,
            ))
        })
        .transpose()
    }

    pub async fn comment_settings(&self, repo: RepositoryId) -> CiResult<CommentSettings> {
        Ok(match self.stored_comment_settings(repo).await? {
            Some((enabled, max_fix_tasks, reviewers)) => CommentSettings {
                enabled,
                max_fix_tasks,
                reviewers: reviewers.0.into_iter().map(|r| r.login).collect(),
            },
            None => CommentSettings::default(),
        })
    }

    /// Store checked settings. Only comments written from now on count for
    /// logins that were not active before.
    pub async fn set_comment_settings(
        &self,
        repo: RepositoryId,
        settings: CommentSettings,
        now: DateTime<Utc>,
    ) -> CiResult<()> {
        let s = settings.checked()?;
        let (was_enabled, _, before) =
            self.stored_comment_settings(repo)
                .await?
                .unwrap_or((false, 0, Reviewers::default()));
        let reviewers = before.updated(was_enabled, &s.reviewers, now);
        sqlx::query(
            "INSERT INTO pr_comment_settings (repository_id, enabled, max_fix_tasks, reviewers_json, updated_at)
             VALUES (?,?,?,?,?)
             ON CONFLICT (repository_id) DO UPDATE SET enabled=excluded.enabled, max_fix_tasks=excluded.max_fix_tasks,
               reviewers_json=excluded.reviewers_json, updated_at=excluded.updated_at",
        )
        .bind(repo.to_string())
        .bind(s.enabled)
        .bind(i64::from(s.max_fix_tasks))
        .bind(serde_json::to_string(&reviewers)?)
        .bind(ts(now))
        .execute(self.pool())
        .await?;
        Ok(())
    }

    pub async fn comment_repos(&self) -> CiResult<Vec<CommentRepo>> {
        let rows = sqlx::query(
            "SELECT s.repository_id, s.max_fix_tasks, s.reviewers_json, s.rate_limited_until,
                    c.rate_limited_until AS ci_rate_limited_until
             FROM pr_comment_settings s LEFT JOIN ci_watch_settings c USING (repository_id)
             WHERE s.enabled = 1 ORDER BY s.repository_id",
        )
        .fetch_all(self.pool())
        .await?;
        rows.iter()
            .map(|r| {
                Ok(CommentRepo {
                    repository_id: parse_id(
                        "repository",
                        &r.try_get::<String, _>("repository_id")?,
                    )?,
                    max_fix_tasks: r.try_get::<i64, _>("max_fix_tasks")? as u32,
                    reviewers: serde_json::from_str(r.try_get("reviewers_json")?)?,
                    rate_limited_until: opt_ts(r.try_get("rate_limited_until")?)?
                        .max(opt_ts(r.try_get("ci_rate_limited_until")?)?),
                })
            })
            .collect()
    }

    /// Watched open PRs whose comments are due for a check.
    pub async fn comments_due(
        &self,
        repo: RepositoryId,
        now: DateTime<Utc>,
        limit: usize,
    ) -> CiResult<Vec<CommentRow>> {
        let (id, now) = (repo.to_string(), ts(now));
        sqlx::query(
            "INSERT INTO pr_comment_prs (repository_id, pr_number, updated_at)
             SELECT repository_id, pr_number, ? FROM ci_watch_prs WHERE repository_id=? AND closed_at IS NULL
             ON CONFLICT (repository_id, pr_number) DO NOTHING",
        )
        .bind(&now)
        .bind(&id)
        .execute(self.pool())
        .await?;
        let rows = sqlx::query(
            "SELECT c.pr_number, w.employee_id, w.source_task_id, c.pr_etag, c.reviews_etag, c.comments_etag,
                    c.next_check_at, c.consecutive_errors
             FROM pr_comment_prs c JOIN ci_watch_prs w USING (repository_id, pr_number)
             WHERE c.repository_id=? AND w.closed_at IS NULL AND (c.next_check_at IS NULL OR c.next_check_at <= ?)
             ORDER BY c.next_check_at IS NOT NULL, c.next_check_at, c.pr_number LIMIT ?",
        )
        .bind(&id)
        .bind(&now)
        .bind(i64::try_from(limit).unwrap_or(i64::MAX))
        .fetch_all(self.pool())
        .await?;
        rows.iter()
            .map(|r| {
                Ok(CommentRow {
                    repository_id: repo,
                    pr_number: r.try_get::<i64, _>("pr_number")? as u64,
                    employee_id: parse_id("employee", &r.try_get::<String, _>("employee_id")?)?,
                    source_task_id: r
                        .try_get::<Option<String>, _>("source_task_id")?
                        .map(|s| parse_id("task", &s))
                        .transpose()?,
                    pr_etag: r.try_get("pr_etag")?,
                    reviews_etag: r.try_get("reviews_etag")?,
                    comments_etag: r.try_get("comments_etag")?,
                    next_check_at: opt_ts(r.try_get("next_check_at")?)?,
                    consecutive_errors: r.try_get::<i64, _>("consecutive_errors")? as u32,
                })
            })
            .collect()
    }

    /// A successful check. The task counter belongs to the claims.
    pub async fn save_comment_poll(&self, row: &CommentRow, now: DateTime<Utc>) -> CiResult<()> {
        sqlx::query(
            "UPDATE pr_comment_prs SET pr_etag=?, reviews_etag=?, comments_etag=?, next_check_at=?,
               consecutive_errors=0, last_error=NULL, last_checked_at=?, updated_at=?
             WHERE repository_id=? AND pr_number=?",
        )
        .bind(&row.pr_etag)
        .bind(&row.reviews_etag)
        .bind(&row.comments_etag)
        .bind(row.next_check_at.map(ts))
        .bind(ts(now))
        .bind(ts(now))
        .bind(row.repository_id.to_string())
        .bind(row.pr_number as i64)
        .execute(self.pool())
        .await?;
        Ok(())
    }

    /// A failed check: the stored ETags stay as they were.
    pub async fn comment_poll_failed(
        &self,
        row: &CommentRow,
        errors: u32,
        message: &str,
        retry_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> CiResult<()> {
        sqlx::query(
            "UPDATE pr_comment_prs SET consecutive_errors=?, last_error=?, next_check_at=?, last_checked_at=?, updated_at=?
             WHERE repository_id=? AND pr_number=?",
        )
        .bind(i64::from(errors))
        .bind(message)
        .bind(ts(retry_at))
        .bind(ts(now))
        .bind(ts(now))
        .bind(row.repository_id.to_string())
        .bind(row.pr_number as i64)
        .execute(self.pool())
        .await?;
        Ok(())
    }

    /// GitHub reports the PR merged or closed: nothing watches it any more.
    pub async fn close_pr(&self, repo: RepositoryId, pr: u64, now: DateTime<Utc>) -> CiResult<()> {
        sqlx::query(
            "UPDATE ci_watch_prs SET closed_at=?, next_check_at=NULL, updated_at=?
             WHERE repository_id=? AND pr_number=? AND closed_at IS NULL",
        )
        .bind(ts(now))
        .bind(ts(now))
        .bind(repo.to_string())
        .bind(pr as i64)
        .execute(self.pool())
        .await?;
        Ok(())
    }

    /// (kind, GitHub id) of everything already handled on a PR.
    pub async fn handled(&self, repo: RepositoryId, pr: u64) -> CiResult<HashSet<(String, u64)>> {
        let rows = sqlx::query(
            "SELECT kind, github_id FROM pr_comment_handled WHERE repository_id=? AND pr_number=?",
        )
        .bind(repo.to_string())
        .bind(pr as i64)
        .fetch_all(self.pool())
        .await?;
        rows.iter()
            .map(|r| Ok((r.try_get("kind")?, r.try_get::<i64, _>("github_id")? as u64)))
            .collect()
    }

    /// Claim these comments, once: one task (counted), telling the owner, or
    /// nothing. Comments past the cap are handled too, so raising the cap
    /// later does not bring old ones back.
    pub async fn claim_comments(
        &self,
        repo: RepositoryId,
        pr: u64,
        max_tasks: u32,
        comments: &[ReviewComment],
        now: DateTime<Utc>,
    ) -> CiResult<Claim> {
        let id = repo.to_string();
        let mut tx = self.pool().begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query(
            "SELECT fix_tasks, owner_notified_at FROM pr_comment_prs WHERE repository_id=? AND pr_number=?",
        )
        .bind(&id)
        .bind(pr as i64)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| CiError::NotFound(format!("watched PR #{pr}")))?;
        let tasks = row.try_get::<i64, _>("fix_tasks")? as u32;
        let notified: Option<String> = row.try_get("owner_notified_at")?;
        let (claim, outcome) = if tasks < max_tasks {
            let attempt = tasks + 1;
            sqlx::query(
                "UPDATE pr_comment_prs SET fix_tasks=? WHERE repository_id=? AND pr_number=?",
            )
            .bind(i64::from(attempt))
            .bind(&id)
            .bind(pr as i64)
            .execute(&mut *tx)
            .await?;
            (Claim::Task { attempt }, "task")
        } else if notified.is_none() {
            sqlx::query(
                "UPDATE pr_comment_prs SET owner_notified_at=? WHERE repository_id=? AND pr_number=?",
            )
            .bind(ts(now))
            .bind(&id)
            .bind(pr as i64)
            .execute(&mut *tx)
            .await?;
            (Claim::NotifyOwner, "owner_notified")
        } else {
            (Claim::Suppressed, "suppressed")
        };
        for c in comments {
            sqlx::query(
                "INSERT INTO pr_comment_handled (repository_id, pr_number, kind, github_id, outcome, created_at)
                 VALUES (?,?,?,?,?,?)",
            )
            .bind(&id)
            .bind(pr as i64)
            .bind(c.kind.as_str())
            .bind(c.id as i64)
            .bind(outcome)
            .bind(ts(now))
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(claim)
    }

    pub async fn attach_comment_task(
        &self,
        repo: RepositoryId,
        pr: u64,
        comments: &[ReviewComment],
        task: TaskId,
    ) -> CiResult<()> {
        let mut tx = self.pool().begin_with("BEGIN IMMEDIATE").await?;
        for c in comments {
            sqlx::query(
                "UPDATE pr_comment_handled SET task_id=? WHERE repository_id=? AND pr_number=? AND kind=? AND github_id=?",
            )
            .bind(task.to_string())
            .bind(repo.to_string())
            .bind(pr as i64)
            .bind(c.kind.as_str())
            .bind(c.id as i64)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Undo a claim whose task or notification could not be delivered.
    pub async fn release_comments(
        &self,
        repo: RepositoryId,
        pr: u64,
        comments: &[ReviewComment],
        claim: Claim,
    ) -> CiResult<()> {
        let id = repo.to_string();
        let mut tx = self.pool().begin_with("BEGIN IMMEDIATE").await?;
        for c in comments {
            sqlx::query(
                "DELETE FROM pr_comment_handled WHERE repository_id=? AND pr_number=? AND kind=? AND github_id=?",
            )
            .bind(&id)
            .bind(pr as i64)
            .bind(c.kind.as_str())
            .bind(c.id as i64)
            .execute(&mut *tx)
            .await?;
        }
        let undo = match claim {
            Claim::Task { .. } => Some(
                "UPDATE pr_comment_prs SET fix_tasks=MAX(fix_tasks-1, 0) WHERE repository_id=? AND pr_number=?",
            ),
            Claim::NotifyOwner => Some(
                "UPDATE pr_comment_prs SET owner_notified_at=NULL WHERE repository_id=? AND pr_number=?",
            ),
            Claim::Suppressed | Claim::AlreadyHandled => None,
        };
        if let Some(sql) = undo {
            sqlx::query(sql)
                .bind(&id)
                .bind(pr as i64)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Free comments claimed for a task that was never attached (the app
    /// ended in between). The attempt stays counted: the task may exist.
    pub async fn release_unfinished(&self, repo: RepositoryId, pr: u64) -> CiResult<()> {
        sqlx::query(
            "DELETE FROM pr_comment_handled WHERE repository_id=? AND pr_number=? AND outcome='task' AND task_id IS NULL",
        )
        .bind(repo.to_string())
        .bind(pr as i64)
        .execute(self.pool())
        .await?;
        Ok(())
    }

    /// A listed reviewer approved: the task counter starts again, once per
    /// approval.
    pub async fn record_approval(
        &self,
        repo: RepositoryId,
        pr: u64,
        review: u64,
        now: DateTime<Utc>,
    ) -> CiResult<()> {
        let mut tx = self.pool().begin_with("BEGIN IMMEDIATE").await?;
        let new = sqlx::query(
            "INSERT INTO pr_comment_handled (repository_id, pr_number, kind, github_id, outcome, created_at)
             VALUES (?,?,'approval',?,'reset',?) ON CONFLICT DO NOTHING",
        )
        .bind(repo.to_string())
        .bind(pr as i64)
        .bind(review as i64)
        .bind(ts(now))
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if new > 0 {
            sqlx::query(
                "UPDATE pr_comment_prs SET fix_tasks=0, owner_notified_at=NULL WHERE repository_id=? AND pr_number=?",
            )
            .bind(repo.to_string())
            .bind(pr as i64)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// The newest task made from comments on a PR.
    pub async fn latest_comment_task(
        &self,
        repo: RepositoryId,
        pr: u64,
    ) -> CiResult<Option<TaskId>> {
        let id: Option<String> = sqlx::query_scalar(
            "SELECT task_id FROM pr_comment_handled WHERE repository_id=? AND pr_number=? AND task_id IS NOT NULL
             ORDER BY created_at DESC, rowid DESC LIMIT 1",
        )
        .bind(repo.to_string())
        .bind(pr as i64)
        .fetch_optional(self.pool())
        .await?;
        id.map(|s| parse_id("task", &s)).transpose()
    }

    /// Open PRs whose comments are checked, newest first.
    pub async fn comment_status(&self, repo: RepositoryId) -> CiResult<Vec<PrCommentStatus>> {
        let rows = sqlx::query(
            "SELECT c.pr_number, w.employee_id, c.fix_tasks, c.owner_notified_at, c.last_checked_at,
                    c.next_check_at, c.last_error,
                    (SELECT h.task_id FROM pr_comment_handled h WHERE h.repository_id=c.repository_id
                       AND h.pr_number=c.pr_number AND h.task_id IS NOT NULL
                     ORDER BY h.created_at DESC, h.rowid DESC LIMIT 1) AS last_task,
                    (SELECT COUNT(*) FROM pr_comment_handled h WHERE h.repository_id=c.repository_id
                       AND h.pr_number=c.pr_number AND h.outcome IN ('owner_notified', 'suppressed')
                       AND h.created_at >= c.owner_notified_at) AS left_to_owner
             FROM pr_comment_prs c JOIN ci_watch_prs w USING (repository_id, pr_number)
             WHERE c.repository_id=? AND w.closed_at IS NULL ORDER BY c.pr_number DESC",
        )
        .bind(repo.to_string())
        .fetch_all(self.pool())
        .await?;
        rows.iter()
            .map(|r| {
                Ok(PrCommentStatus {
                    repository_id: repo,
                    pr_number: r.try_get::<i64, _>("pr_number")? as u64,
                    employee_id: parse_id("employee", &r.try_get::<String, _>("employee_id")?)?,
                    last_task: r
                        .try_get::<Option<String>, _>("last_task")?
                        .map(|s| parse_id("task", &s))
                        .transpose()?,
                    fix_tasks: r.try_get::<i64, _>("fix_tasks")? as u32,
                    left_to_owner: r.try_get::<i64, _>("left_to_owner")? as u32,
                    owner_notified_at: opt_ts(r.try_get("owner_notified_at")?)?,
                    last_checked_at: opt_ts(r.try_get("last_checked_at")?)?,
                    next_check_at: opt_ts(r.try_get("next_check_at")?)?,
                    last_error: r.try_get("last_error")?,
                })
            })
            .collect()
    }
}
