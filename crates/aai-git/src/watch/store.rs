//! Persistence for watches and issue claims.

use super::{ClaimState, IssueClaim, IssueWatch, WatchConfig};
use crate::error::{GitError, GitResult};
use crate::ids::{ClaimId, RepositoryId, WatchId, enum_parse, enum_str, parse_id, parse_opt_id};
use aai_core::id::{EmployeeId, TaskId};
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use sqlx::{Row, SqlitePool};

fn opt_ts(s: Option<String>) -> Result<Option<DateTime<Utc>>, StorageError> {
    s.map(|s| parse_ts(&s)).transpose()
}

#[derive(Clone)]
pub struct WatchStore {
    pool: SqlitePool,
}

const WATCH_COLS: &str = "id, repository_id, enabled, config, started_at, cursor_since, etag, last_polled_at, rate_limited_until, last_error, created_at, updated_at";

impl WatchStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Create the watch for a repository. A repository has at most one.
    pub async fn insert(&self, w: &IssueWatch) -> GitResult<()> {
        let r = sqlx::query(sqlx::AssertSqlSafe(format!("INSERT INTO git_issue_watches ({WATCH_COLS}) VALUES (?,?,?,?,?,?,?,?,?,?,?,?) ON CONFLICT (repository_id) DO NOTHING")))
            .bind(w.id.to_string())
            .bind(w.repository_id.to_string())
            .bind(w.enabled)
            .bind(serde_json::to_string(&w.config)?)
            .bind(ts(w.started_at))
            .bind(w.cursor_since.map(ts))
            .bind(&w.etag)
            .bind(w.last_polled_at.map(ts))
            .bind(w.rate_limited_until.map(ts))
            .bind(&w.last_error)
            .bind(ts(w.created_at))
            .bind(ts(w.updated_at))
            .execute(&self.pool)
            .await?;
        if r.rows_affected() == 0 {
            return Err(GitError::Conflict(
                "this repository already has an issue watch".into(),
            ));
        }
        Ok(())
    }

    pub async fn get(&self, id: WatchId) -> GitResult<Option<IssueWatch>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {WATCH_COLS} FROM git_issue_watches WHERE id=?"
        )))
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| watch_from_row(&r)).transpose()?)
    }

    pub async fn for_repository(&self, repo: RepositoryId) -> GitResult<Option<IssueWatch>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {WATCH_COLS} FROM git_issue_watches WHERE repository_id=?"
        )))
        .bind(repo.to_string())
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| watch_from_row(&r)).transpose()?)
    }

    pub async fn list(&self, enabled_only: bool) -> GitResult<Vec<IssueWatch>> {
        let filter = if enabled_only {
            "WHERE enabled = 1"
        } else {
            ""
        };
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {WATCH_COLS} FROM git_issue_watches {filter} ORDER BY created_at"
        )))
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(watch_from_row).collect::<Result<_, _>>()?)
    }

    pub async fn set_enabled(&self, id: WatchId, enabled: bool) -> GitResult<bool> {
        let r = sqlx::query("UPDATE git_issue_watches SET enabled=?, updated_at=? WHERE id=?")
            .bind(enabled)
            .bind(ts(aai_core::now()))
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Replace the configuration. The ETag is dropped because different filters
    /// make previously skipped issues relevant again.
    pub async fn set_config(&self, id: WatchId, config: &WatchConfig) -> GitResult<bool> {
        let r = sqlx::query(
            "UPDATE git_issue_watches SET config=?, etag=NULL, updated_at=? WHERE id=?",
        )
        .bind(serde_json::to_string(config)?)
        .bind(ts(aai_core::now()))
        .bind(id.to_string())
        .execute(&self.pool)
        .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Persist the polling position after a poll.
    pub async fn save_poll_state(&self, w: &IssueWatch) -> GitResult<()> {
        sqlx::query("UPDATE git_issue_watches SET cursor_since=?, etag=?, last_polled_at=?, rate_limited_until=?, last_error=?, updated_at=? WHERE id=?")
            .bind(w.cursor_since.map(ts))
            .bind(&w.etag)
            .bind(w.last_polled_at.map(ts))
            .bind(w.rate_limited_until.map(ts))
            .bind(&w.last_error)
            .bind(ts(aai_core::now()))
            .bind(w.id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Make the next poll look at issues updated at or after `to` again: the
    /// cursor moves back if it is later, and the ETag is dropped so the poll is
    /// not answered with "nothing changed".
    pub async fn rewind(&self, repo: RepositoryId, to: DateTime<Utc>) -> GitResult<()> {
        sqlx::query(
            "UPDATE git_issue_watches SET etag=NULL,
             cursor_since = CASE WHEN cursor_since IS NOT NULL AND cursor_since > ? THEN ? ELSE cursor_since END,
             updated_at=? WHERE repository_id=?",
        )
        .bind(ts(to))
        .bind(ts(to))
        .bind(ts(aai_core::now()))
        .bind(repo.to_string())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn delete(&self, id: WatchId) -> GitResult<bool> {
        let r = sqlx::query("DELETE FROM git_issue_watches WHERE id=?")
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }
}

fn watch_from_row(r: &sqlx::sqlite::SqliteRow) -> Result<IssueWatch, StorageError> {
    let id: String = r.get("id");
    let repo: String = r.get("repository_id");
    Ok(IssueWatch {
        id: parse_id(&id, "watch")?,
        repository_id: parse_id(&repo, "repository")?,
        enabled: r.get("enabled"),
        config: serde_json::from_str(r.get("config"))?,
        started_at: parse_ts(r.get("started_at"))?,
        cursor_since: opt_ts(r.get("cursor_since"))?,
        etag: r.get("etag"),
        last_polled_at: opt_ts(r.get("last_polled_at"))?,
        rate_limited_until: opt_ts(r.get("rate_limited_until"))?,
        last_error: r.get("last_error"),
        created_at: parse_ts(r.get("created_at"))?,
        updated_at: parse_ts(r.get("updated_at"))?,
    })
}

/// Changes applied when a claim advances. `None` fields are left as they are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimUpdate {
    pub state: ClaimState,
    pub task_id: Option<TaskId>,
    pub employee_id: Option<EmployeeId>,
    pub pr_number: Option<u64>,
    pub note: Option<String>,
}

impl ClaimUpdate {
    pub fn to(state: ClaimState) -> Self {
        Self {
            state,
            task_id: None,
            employee_id: None,
            pr_number: None,
            note: None,
        }
    }
    pub fn task(mut self, task: TaskId) -> Self {
        self.task_id = Some(task);
        self
    }
    pub fn employee(mut self, employee: EmployeeId) -> Self {
        self.employee_id = Some(employee);
        self
    }
    pub fn pr(mut self, number: u64) -> Self {
        self.pr_number = Some(number);
        self
    }
    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }
}

#[derive(Clone)]
pub struct ClaimStore {
    pool: SqlitePool,
}

const CLAIM_COLS: &str = "id, watch_id, repository_id, issue_number, issue_url, issue_updated_at, state, task_id, employee_id, pr_number, note, claimed_at, updated_at";
const ACTIVE_STATES: &str = "('claimed','task_created','in_progress','pr_opened')";

impl ClaimStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Claim an issue. Returns `None` when it is already claimed - by an
    /// earlier poll, a concurrent poll or another machine. The database's
    /// unique constraint decides, so exactly one caller ever gets `Some`.
    pub async fn try_claim(
        &self,
        watch: Option<WatchId>,
        repo: RepositoryId,
        issue_number: u64,
        issue_url: &str,
        issue_updated_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> GitResult<Option<IssueClaim>> {
        let claim = IssueClaim {
            id: ClaimId::new(),
            watch_id: watch,
            repository_id: repo,
            issue_number,
            issue_url: issue_url.to_string(),
            issue_updated_at,
            state: ClaimState::Claimed,
            task_id: None,
            employee_id: None,
            pr_number: None,
            note: None,
            claimed_at: now,
            updated_at: now,
        };
        let r = sqlx::query(
            "INSERT INTO git_issue_claims (id, watch_id, repository_id, issue_number, issue_url, issue_updated_at, state, claimed_at, updated_at)
             VALUES (?,?,?,?,?,?,?,?,?) ON CONFLICT (repository_id, issue_number) DO NOTHING",
        )
        .bind(claim.id.to_string())
        .bind(watch.map(|w| w.to_string()))
        .bind(repo.to_string())
        .bind(issue_number as i64)
        .bind(issue_url)
        .bind(ts(issue_updated_at))
        .bind(enum_str(&claim.state)?)
        .bind(ts(now))
        .bind(ts(now))
        .execute(&self.pool)
        .await?;
        Ok((r.rows_affected() == 1).then_some(claim))
    }

    pub async fn get(
        &self,
        repo: RepositoryId,
        issue_number: u64,
    ) -> GitResult<Option<IssueClaim>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {CLAIM_COLS} FROM git_issue_claims WHERE repository_id=? AND issue_number=?"
        )))
        .bind(repo.to_string())
        .bind(issue_number as i64)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| claim_from_row(&r)).transpose()?)
    }

    /// Claims of a repository, newest first; optionally only one state.
    pub async fn list(
        &self,
        repo: RepositoryId,
        state: Option<ClaimState>,
    ) -> GitResult<Vec<IssueClaim>> {
        let state = state.map(|s| enum_str(&s)).transpose()?;
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {CLAIM_COLS} FROM git_issue_claims WHERE repository_id=? AND (? IS NULL OR state=?) ORDER BY claimed_at DESC, issue_number DESC"
        )))
        .bind(repo.to_string())
        .bind(&state)
        .bind(&state)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(claim_from_row).collect::<Result<_, _>>()?)
    }

    pub async fn for_task(&self, task: TaskId) -> GitResult<Vec<IssueClaim>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {CLAIM_COLS} FROM git_issue_claims WHERE task_id=? ORDER BY claimed_at"
        )))
        .bind(task.to_string())
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(claim_from_row).collect::<Result<_, _>>()?)
    }

    pub async fn for_pull_request(
        &self,
        repo: RepositoryId,
        pr_number: u64,
    ) -> GitResult<Option<IssueClaim>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!("SELECT {CLAIM_COLS} FROM git_issue_claims WHERE repository_id=? AND pr_number=? ORDER BY claimed_at DESC LIMIT 1")))
            .bind(repo.to_string())
            .bind(pr_number as i64)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(|r| claim_from_row(&r)).transpose()?)
    }

    /// Claims still occupying a concurrency slot.
    pub async fn count_active(&self, repo: RepositoryId) -> GitResult<u32> {
        let n: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT COUNT(*) FROM git_issue_claims WHERE repository_id=? AND state IN {ACTIVE_STATES}")))
            .bind(repo.to_string())
            .fetch_one(&self.pool)
            .await?;
        Ok(n as u32)
    }

    /// Issues claimed at or after `since` (for the daily cap).
    pub async fn count_since(&self, repo: RepositoryId, since: DateTime<Utc>) -> GitResult<u32> {
        let n: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM git_issue_claims WHERE repository_id=? AND claimed_at >= ?",
        )
        .bind(repo.to_string())
        .bind(ts(since))
        .fetch_one(&self.pool)
        .await?;
        Ok(n as u32)
    }

    /// Move a claim to a new state (compare-and-swap on the previous state).
    pub async fn advance(
        &self,
        repo: RepositoryId,
        issue_number: u64,
        update: &ClaimUpdate,
    ) -> GitResult<IssueClaim> {
        let current = self
            .get(repo, issue_number)
            .await?
            .ok_or_else(|| GitError::not_found("issue claim", format!("#{issue_number}")))?;
        if !current.state.can_become(update.state) {
            return Err(GitError::Conflict(format!(
                "issue #{issue_number} is {:?} and cannot become {:?}",
                current.state, update.state
            )));
        }
        let r = sqlx::query(
            "UPDATE git_issue_claims SET state=?, task_id=COALESCE(?, task_id), employee_id=COALESCE(?, employee_id),
             pr_number=COALESCE(?, pr_number), note=COALESCE(?, note), updated_at=?
             WHERE repository_id=? AND issue_number=? AND state=?",
        )
        .bind(enum_str(&update.state)?)
        .bind(update.task_id.map(|t| t.to_string()))
        .bind(update.employee_id.map(|e| e.to_string()))
        .bind(update.pr_number.map(|n| n as i64))
        .bind(&update.note)
        .bind(ts(aai_core::now()))
        .bind(repo.to_string())
        .bind(issue_number as i64)
        .bind(enum_str(&current.state)?)
        .execute(&self.pool)
        .await?;
        if r.rows_affected() == 0 {
            return Err(GitError::Conflict(format!(
                "issue #{issue_number} changed state concurrently; retry"
            )));
        }
        self.get(repo, issue_number)
            .await?
            .ok_or_else(|| GitError::not_found("issue claim", format!("#{issue_number}")))
    }

    /// Delete the claim row. Prefer `IssueWatcher::release_claim`, which also
    /// rewinds the watch so a later poll offers the issue again. Use
    /// `Abandoned` instead to stop without re-offering.
    pub async fn release(&self, repo: RepositoryId, issue_number: u64) -> GitResult<bool> {
        let r =
            sqlx::query("DELETE FROM git_issue_claims WHERE repository_id=? AND issue_number=?")
                .bind(repo.to_string())
                .bind(issue_number as i64)
                .execute(&self.pool)
                .await?;
        Ok(r.rows_affected() > 0)
    }
}

fn claim_from_row(r: &sqlx::sqlite::SqliteRow) -> Result<IssueClaim, StorageError> {
    let id: String = r.get("id");
    let repo: String = r.get("repository_id");
    Ok(IssueClaim {
        id: parse_id(&id, "claim")?,
        watch_id: parse_opt_id(r.get("watch_id"), "watch")?,
        repository_id: parse_id(&repo, "repository")?,
        issue_number: r.get::<i64, _>("issue_number") as u64,
        issue_url: r.get("issue_url"),
        issue_updated_at: parse_ts(r.get("issue_updated_at"))?,
        state: enum_parse(r.get("state"))?,
        task_id: parse_opt_id(r.get("task_id"), "task")?,
        employee_id: parse_opt_id(r.get("employee_id"), "employee")?,
        pr_number: r.get::<Option<i64>, _>("pr_number").map(|n| n as u64),
        note: r.get("note"),
        claimed_at: parse_ts(r.get("claimed_at"))?,
        updated_at: parse_ts(r.get("updated_at"))?,
    })
}
