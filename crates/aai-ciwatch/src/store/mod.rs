//! Persistence: owner settings and per-PR poll state. Every statement is a
//! constant; read-then-write sequences run in `BEGIN IMMEDIATE`.

mod comments;
mod failures;

pub use comments::{CommentRepo, CommentRow};
pub use failures::{Claim, FailureRow};

use crate::error::{CiError, CiResult};
use crate::model::{CheckInfo, CiState, RunInfo, WatchSettings};
use aai_core::id::{EmployeeId, TaskId};
use aai_git::RepositoryId;
use aai_storage::{parse_ts, ts};
use chrono::{DateTime, Utc};
use sqlx::{Row, SqlitePool};
use std::str::FromStr;

#[derive(Clone)]
pub struct CiStore {
    pool: SqlitePool,
}

/// Poll state of one watched pull request.
#[derive(Debug, Clone, PartialEq)]
pub struct PrRow {
    pub repository_id: RepositoryId,
    pub pr_number: u64,
    pub employee_id: EmployeeId,
    pub source_task_id: Option<TaskId>,
    pub head_sha: Option<String>,
    pub pr_etag: Option<String>,
    pub runs_etag: Option<String>,
    pub checks_etag: Option<String>,
    pub runs: Vec<RunInfo>,
    pub checks: Vec<CheckInfo>,
    pub statuses_etag: Option<String>,
    pub statuses: Vec<CheckInfo>,
    pub state: CiState,
    pub failing: Vec<String>,
    pub fix_attempts: u32,
    pub owner_notified_at: Option<DateTime<Utc>>,
    pub closed_at: Option<DateTime<Utc>>,
    pub next_check_at: Option<DateTime<Utc>>,
    pub consecutive_errors: u32,
    pub last_error: Option<String>,
    pub last_checked_at: Option<DateTime<Utc>>,
}

const PR_COLS: &str = "repository_id, pr_number, employee_id, source_task_id, head_sha, pr_etag, runs_etag, checks_etag, runs_json, checks_json, statuses_etag, statuses_json, partly_read, ci_state, failing_json, fix_attempts, owner_notified_at, closed_at, next_check_at, consecutive_errors, last_error, last_checked_at";

pub(crate) fn parse_id<T: FromStr>(what: &str, s: &str) -> CiResult<T> {
    s.parse()
        .map_err(|_| CiError::Storage(format!("corrupt {what} id {s:?}")))
}

pub(crate) fn opt_ts(s: Option<String>) -> CiResult<Option<DateTime<Utc>>> {
    Ok(s.map(|s| parse_ts(&s)).transpose()?)
}

fn pr_from_row(r: &sqlx::sqlite::SqliteRow) -> CiResult<PrRow> {
    let state: String = r.try_get("ci_state")?;
    Ok(PrRow {
        repository_id: parse_id("repository", &r.try_get::<String, _>("repository_id")?)?,
        pr_number: r.try_get::<i64, _>("pr_number")? as u64,
        employee_id: parse_id("employee", &r.try_get::<String, _>("employee_id")?)?,
        source_task_id: r
            .try_get::<Option<String>, _>("source_task_id")?
            .map(|s| parse_id("task", &s))
            .transpose()?,
        head_sha: r.try_get("head_sha")?,
        pr_etag: r.try_get("pr_etag")?,
        runs_etag: r.try_get("runs_etag")?,
        checks_etag: r.try_get("checks_etag")?,
        runs: serde_json::from_str(r.try_get("runs_json")?)?,
        checks: serde_json::from_str(r.try_get("checks_json")?)?,
        statuses_etag: r.try_get("statuses_etag")?,
        statuses: serde_json::from_str(r.try_get("statuses_json")?)?,
        // The CHECK on ci_state (migration 0046) does not know this state.
        state: if r.try_get("partly_read")? {
            CiState::PartlyRead
        } else {
            CiState::parse(&state)
                .ok_or_else(|| CiError::Storage(format!("corrupt ci_state {state:?}")))?
        },
        failing: serde_json::from_str(r.try_get("failing_json")?)?,
        fix_attempts: r.try_get::<i64, _>("fix_attempts")? as u32,
        owner_notified_at: opt_ts(r.try_get("owner_notified_at")?)?,
        closed_at: opt_ts(r.try_get("closed_at")?)?,
        next_check_at: opt_ts(r.try_get("next_check_at")?)?,
        consecutive_errors: r.try_get::<i64, _>("consecutive_errors")? as u32,
        last_error: r.try_get("last_error")?,
        last_checked_at: opt_ts(r.try_get("last_checked_at")?)?,
    })
}

/// A repository the owner enabled CI watching on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnabledRepo {
    pub repository_id: RepositoryId,
    pub max_fix_attempts: u32,
    pub rate_limited_until: Option<DateTime<Utc>>,
}

impl CiStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub(crate) fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub async fn set_settings(
        &self,
        repo: RepositoryId,
        s: WatchSettings,
        now: DateTime<Utc>,
    ) -> CiResult<()> {
        if !(1..=10).contains(&s.max_fix_attempts) {
            return Err(CiError::invalid(
                "max fix attempts must be between 1 and 10",
            ));
        }
        sqlx::query(
            "INSERT INTO ci_watch_settings (repository_id, enabled, max_fix_attempts, updated_at) VALUES (?,?,?,?)
             ON CONFLICT (repository_id) DO UPDATE SET enabled=excluded.enabled,
               max_fix_attempts=excluded.max_fix_attempts, updated_at=excluded.updated_at",
        )
        .bind(repo.to_string())
        .bind(s.enabled)
        .bind(i64::from(s.max_fix_attempts))
        .bind(ts(now))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn settings(&self, repo: RepositoryId) -> CiResult<WatchSettings> {
        let row = sqlx::query(
            "SELECT enabled, max_fix_attempts FROM ci_watch_settings WHERE repository_id=?",
        )
        .bind(repo.to_string())
        .fetch_optional(&self.pool)
        .await?;
        Ok(match row {
            Some(r) => WatchSettings {
                enabled: r.try_get("enabled")?,
                max_fix_attempts: r.try_get::<i64, _>("max_fix_attempts")? as u32,
            },
            None => WatchSettings::default(),
        })
    }

    pub async fn enabled_repos(&self) -> CiResult<Vec<EnabledRepo>> {
        let rows = sqlx::query(
            "SELECT repository_id, max_fix_attempts, rate_limited_until FROM ci_watch_settings WHERE enabled = 1 ORDER BY repository_id",
        )
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| {
                Ok(EnabledRepo {
                    repository_id: parse_id(
                        "repository",
                        &r.try_get::<String, _>("repository_id")?,
                    )?,
                    max_fix_attempts: r.try_get::<i64, _>("max_fix_attempts")? as u32,
                    rate_limited_until: opt_ts(r.try_get("rate_limited_until")?)?,
                })
            })
            .collect()
    }

    pub async fn set_rate_limited(
        &self,
        repo: RepositoryId,
        until: Option<DateTime<Utc>>,
    ) -> CiResult<()> {
        for sql in [
            "UPDATE ci_watch_settings SET rate_limited_until=? WHERE repository_id=?",
            "UPDATE pr_comment_settings SET rate_limited_until=? WHERE repository_id=?",
        ] {
            sqlx::query(sql)
                .bind(until.map(ts))
                .bind(repo.to_string())
                .execute(&self.pool)
                .await?;
        }
        Ok(())
    }

    /// Start watching open PRs agents opened (from `git_trace`), and stop
    /// watching those the trace records as merged or closed.
    pub async fn discover(&self, repo: RepositoryId, now: DateTime<Utc>) -> CiResult<()> {
        let now = ts(now);
        sqlx::query(
            "INSERT INTO ci_watch_prs (repository_id, pr_number, employee_id, source_task_id, created_at, updated_at)
             SELECT repository_id, pr_number, employee_id, task_id, ?, ? FROM git_trace
             WHERE repository_id = ? AND pr_state = 'open' AND pr_number IS NOT NULL AND employee_id IS NOT NULL
             ON CONFLICT (repository_id, pr_number) DO NOTHING",
        )
        .bind(&now)
        .bind(&now)
        .bind(repo.to_string())
        .execute(&self.pool)
        .await?;
        sqlx::query(
            "UPDATE ci_watch_prs SET closed_at=?, updated_at=? WHERE repository_id=? AND closed_at IS NULL
             AND EXISTS (SELECT 1 FROM git_trace t WHERE t.repository_id = ci_watch_prs.repository_id
                         AND t.pr_number = ci_watch_prs.pr_number AND t.pr_state IN ('merged', 'closed'))",
        )
        .bind(&now)
        .bind(&now)
        .bind(repo.to_string())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Open PRs due for a poll, most overdue first.
    pub async fn due(
        &self,
        repo: RepositoryId,
        now: DateTime<Utc>,
        limit: usize,
    ) -> CiResult<Vec<PrRow>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {PR_COLS} FROM ci_watch_prs WHERE repository_id=? AND closed_at IS NULL
             AND (next_check_at IS NULL OR next_check_at <= ?) ORDER BY next_check_at IS NOT NULL, next_check_at, pr_number LIMIT ?"
        )))
        .bind(repo.to_string())
        .bind(ts(now))
        .bind(i64::try_from(limit).unwrap_or(i64::MAX))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(pr_from_row).collect()
    }

    pub async fn get(&self, repo: RepositoryId, pr: u64) -> CiResult<Option<PrRow>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {PR_COLS} FROM ci_watch_prs WHERE repository_id=? AND pr_number=?"
        )))
        .bind(repo.to_string())
        .bind(pr as i64)
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(pr_from_row).transpose()
    }

    pub async fn list(&self, repo: RepositoryId) -> CiResult<Vec<PrRow>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {PR_COLS} FROM ci_watch_prs WHERE repository_id=? ORDER BY pr_number DESC"
        )))
        .bind(repo.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(pr_from_row).collect()
    }

    /// Write the poll fields of `row` (attempt counter and owner flag are
    /// owned by the claim transactions and are not touched here).
    pub async fn save_poll(&self, row: &PrRow, now: DateTime<Utc>) -> CiResult<()> {
        let partly_read = row.state == CiState::PartlyRead;
        let stored_state = if partly_read {
            CiState::Unknown
        } else {
            row.state
        };
        sqlx::query(
            "UPDATE ci_watch_prs SET head_sha=?, pr_etag=?, runs_etag=?, checks_etag=?, runs_json=?, checks_json=?,
               statuses_etag=?, statuses_json=?, partly_read=?,
               ci_state=?, failing_json=?, closed_at=?, next_check_at=?, consecutive_errors=?, last_error=?,
               last_checked_at=?, updated_at=? WHERE repository_id=? AND pr_number=?",
        )
        .bind(&row.head_sha)
        .bind(&row.pr_etag)
        .bind(&row.runs_etag)
        .bind(&row.checks_etag)
        .bind(serde_json::to_string(&row.runs)?)
        .bind(serde_json::to_string(&row.checks)?)
        .bind(&row.statuses_etag)
        .bind(serde_json::to_string(&row.statuses)?)
        .bind(partly_read)
        .bind(stored_state.as_str())
        .bind(serde_json::to_string(&row.failing)?)
        .bind(row.closed_at.map(ts))
        .bind(row.next_check_at.map(ts))
        .bind(i64::from(row.consecutive_errors))
        .bind(&row.last_error)
        .bind(row.last_checked_at.map(ts))
        .bind(ts(now))
        .bind(row.repository_id.to_string())
        .bind(row.pr_number as i64)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// CI went green on a new head: the next failure starts a fresh streak.
    pub async fn reset_attempts(&self, repo: RepositoryId, pr: u64) -> CiResult<()> {
        sqlx::query("UPDATE ci_watch_prs SET fix_attempts=0, owner_notified_at=NULL WHERE repository_id=? AND pr_number=?")
            .bind(repo.to_string())
            .bind(pr as i64)
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}
