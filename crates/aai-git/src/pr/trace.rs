//! Traceability: task → branch → commits → pull request → merge → release.
//!
//! One record per (repository, branch). The UI reads these to show how a
//! request became shipped code; nothing here is inferred, every link is
//! written by the service at the moment the step happens.

use crate::ids::{RepositoryId, TraceId, enum_parse, enum_str, parse_id, parse_opt_id};
use aai_core::id::{EmployeeId, TaskId};
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TracePrState {
    /// Manual mode: branch pushed and description prepared, PR not opened yet.
    DraftPrepared,
    Open,
    Merged,
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceRecord {
    pub id: TraceId,
    pub repository_id: RepositoryId,
    pub task_id: Option<TaskId>,
    pub employee_id: Option<EmployeeId>,
    pub issue_number: Option<u64>,
    pub branch: String,
    pub base_branch: Option<String>,
    /// Commit ids recorded on this branch, oldest first.
    pub commits: Vec<String>,
    pub pr_number: Option<u64>,
    pub pr_url: Option<String>,
    pub pr_state: Option<TracePrState>,
    pub merge_commit: Option<String>,
    pub merged_at: Option<DateTime<Utc>>,
    pub release_tag: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// What is known when a branch starts being tracked.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BranchLink {
    pub task_id: Option<TaskId>,
    pub employee_id: Option<EmployeeId>,
    pub issue_number: Option<u64>,
    pub base_branch: Option<String>,
}

#[derive(Clone)]
pub struct TraceStore {
    pool: SqlitePool,
}

const COLS: &str = "id, repository_id, task_id, employee_id, issue_number, branch, base_branch, commits, pr_number, pr_url, pr_state, merge_commit, merged_at, release_tag, created_at, updated_at";

impl TraceStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Start (or enrich) the record for a branch. Existing links are kept when
    /// the new value is absent.
    pub async fn link_branch(
        &self,
        repo: RepositoryId,
        branch: &str,
        link: &BranchLink,
    ) -> Result<TraceRecord, StorageError> {
        let now = ts(aai_core::now());
        sqlx::query(
            "INSERT INTO git_trace (id, repository_id, task_id, employee_id, issue_number, branch, base_branch, created_at, updated_at)
             VALUES (?,?,?,?,?,?,?,?,?)
             ON CONFLICT (repository_id, branch) DO UPDATE SET
               task_id = COALESCE(excluded.task_id, task_id),
               employee_id = COALESCE(excluded.employee_id, employee_id),
               issue_number = COALESCE(excluded.issue_number, issue_number),
               base_branch = COALESCE(excluded.base_branch, base_branch),
               updated_at = excluded.updated_at",
        )
        .bind(TraceId::new().to_string())
        .bind(repo.to_string())
        .bind(link.task_id.map(|t| t.to_string()))
        .bind(link.employee_id.map(|e| e.to_string()))
        .bind(link.issue_number.map(|n| n as i64))
        .bind(branch)
        .bind(&link.base_branch)
        .bind(&now)
        .bind(&now)
        .execute(&self.pool)
        .await?;
        self.for_branch(repo, branch).await?.ok_or_else(|| {
            StorageError::Corrupt(format!("trace for branch {branch:?} vanished after upsert"))
        })
    }

    /// Append a commit to the branch's record (idempotent). The branch is
    /// tracked on first use, so commits are never lost for lack of a prior link.
    pub async fn add_commit(
        &self,
        repo: RepositoryId,
        branch: &str,
        commit: &str,
    ) -> Result<(), StorageError> {
        let mut tx = aai_storage::begin_write(&self.pool).await?;
        let now = ts(aai_core::now());
        sqlx::query("INSERT INTO git_trace (id, repository_id, branch, created_at, updated_at) VALUES (?,?,?,?,?) ON CONFLICT (repository_id, branch) DO NOTHING")
            .bind(TraceId::new().to_string())
            .bind(repo.to_string())
            .bind(branch)
            .bind(&now)
            .bind(&now)
            .execute(&mut *tx)
            .await?;
        let current: String =
            sqlx::query_scalar("SELECT commits FROM git_trace WHERE repository_id=? AND branch=?")
                .bind(repo.to_string())
                .bind(branch)
                .fetch_one(&mut *tx)
                .await?;
        let mut commits: Vec<String> = serde_json::from_str(&current)?;
        if !commits.iter().any(|c| c == commit) {
            commits.push(commit.to_string());
            sqlx::query(
                "UPDATE git_trace SET commits=?, updated_at=? WHERE repository_id=? AND branch=?",
            )
            .bind(serde_json::to_string(&commits)?)
            .bind(&now)
            .bind(repo.to_string())
            .bind(branch)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Record the pull request for a branch (or that a draft was prepared: `number` None).
    pub async fn set_pull_request(
        &self,
        repo: RepositoryId,
        branch: &str,
        number: Option<u64>,
        url: Option<&str>,
        state: TracePrState,
    ) -> Result<bool, StorageError> {
        let r = sqlx::query("UPDATE git_trace SET pr_number=COALESCE(?, pr_number), pr_url=COALESCE(?, pr_url), pr_state=?, updated_at=? WHERE repository_id=? AND branch=?")
            .bind(number.map(|n| n as i64))
            .bind(url)
            .bind(enum_str(&state)?)
            .bind(ts(aai_core::now()))
            .bind(repo.to_string())
            .bind(branch)
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Record that a pull request was merged.
    pub async fn mark_merged(
        &self,
        repo: RepositoryId,
        pr_number: u64,
        merge_commit: Option<&str>,
        merged_at: DateTime<Utc>,
    ) -> Result<bool, StorageError> {
        let r = sqlx::query("UPDATE git_trace SET pr_state=?, merge_commit=COALESCE(?, merge_commit), merged_at=?, updated_at=? WHERE repository_id=? AND pr_number=?")
            .bind(enum_str(&TracePrState::Merged)?)
            .bind(merge_commit)
            .bind(ts(merged_at))
            .bind(ts(aai_core::now()))
            .bind(repo.to_string())
            .bind(pr_number as i64)
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Record that a pull request was closed without merging.
    pub async fn mark_closed(
        &self,
        repo: RepositoryId,
        pr_number: u64,
    ) -> Result<bool, StorageError> {
        let r = sqlx::query("UPDATE git_trace SET pr_state=?, updated_at=? WHERE repository_id=? AND pr_number=? AND merged_at IS NULL")
            .bind(enum_str(&TracePrState::Closed)?)
            .bind(ts(aai_core::now()))
            .bind(repo.to_string())
            .bind(pr_number as i64)
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Record the release that shipped the given merged pull requests.
    pub async fn set_release(
        &self,
        repo: RepositoryId,
        pr_numbers: &[u64],
        tag: &str,
    ) -> Result<u64, StorageError> {
        let mut updated = 0;
        for n in pr_numbers {
            let r = sqlx::query("UPDATE git_trace SET release_tag=?, updated_at=? WHERE repository_id=? AND pr_number=? AND merged_at IS NOT NULL")
                .bind(tag)
                .bind(ts(aai_core::now()))
                .bind(repo.to_string())
                .bind(*n as i64)
                .execute(&self.pool)
                .await?;
            updated += r.rows_affected();
        }
        Ok(updated)
    }

    pub async fn get(&self, id: TraceId) -> Result<Option<TraceRecord>, StorageError> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM git_trace WHERE id=?"
        )))
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(|r| from_row(&r)).transpose()
    }

    pub async fn for_branch(
        &self,
        repo: RepositoryId,
        branch: &str,
    ) -> Result<Option<TraceRecord>, StorageError> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM git_trace WHERE repository_id=? AND branch=?"
        )))
        .bind(repo.to_string())
        .bind(branch)
        .fetch_optional(&self.pool)
        .await?;
        row.map(|r| from_row(&r)).transpose()
    }

    pub async fn for_pull_request(
        &self,
        repo: RepositoryId,
        pr_number: u64,
    ) -> Result<Option<TraceRecord>, StorageError> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM git_trace WHERE repository_id=? AND pr_number=?"
        )))
        .bind(repo.to_string())
        .bind(pr_number as i64)
        .fetch_optional(&self.pool)
        .await?;
        row.map(|r| from_row(&r)).transpose()
    }

    /// Every branch/PR that carried work for a task, oldest first.
    pub async fn for_task(&self, task: TaskId) -> Result<Vec<TraceRecord>, StorageError> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM git_trace WHERE task_id=? ORDER BY created_at"
        )))
        .bind(task.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(from_row).collect()
    }

    /// Most recently updated records of a repository.
    pub async fn for_repository(
        &self,
        repo: RepositoryId,
        limit: u32,
    ) -> Result<Vec<TraceRecord>, StorageError> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM git_trace WHERE repository_id=? ORDER BY updated_at DESC LIMIT ?"
        )))
        .bind(repo.to_string())
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(from_row).collect()
    }
}

fn from_row(r: &sqlx::sqlite::SqliteRow) -> Result<TraceRecord, StorageError> {
    let id: String = r.get("id");
    let repo: String = r.get("repository_id");
    Ok(TraceRecord {
        id: parse_id(&id, "trace")?,
        repository_id: parse_id(&repo, "repository")?,
        task_id: parse_opt_id(r.get("task_id"), "task")?,
        employee_id: parse_opt_id(r.get("employee_id"), "employee")?,
        issue_number: r.get::<Option<i64>, _>("issue_number").map(|n| n as u64),
        branch: r.get("branch"),
        base_branch: r.get("base_branch"),
        commits: serde_json::from_str(r.get("commits"))?,
        pr_number: r.get::<Option<i64>, _>("pr_number").map(|n| n as u64),
        pr_url: r.get("pr_url"),
        pr_state: r
            .get::<Option<String>, _>("pr_state")
            .map(enum_parse)
            .transpose()?,
        merge_commit: r.get("merge_commit"),
        merged_at: r
            .get::<Option<String>, _>("merged_at")
            .map(|s| parse_ts(&s))
            .transpose()?,
        release_tag: r.get("release_tag"),
        created_at: parse_ts(r.get("created_at"))?,
        updated_at: parse_ts(r.get("updated_at"))?,
    })
}
