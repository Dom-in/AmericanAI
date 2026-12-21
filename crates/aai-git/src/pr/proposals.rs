//! Prepared pull requests: one per task branch, with the title, text and
//! files as they were when the work was finished, so a person can look at
//! them and open the pull request with one click.

use crate::ids::{ProposalId, RepositoryId, enum_parse, enum_str, parse_id, parse_opt_id};
use aai_core::id::{EmployeeId, TaskId};
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposalState {
    /// Waits to be opened, or to be updated when it has a number.
    Ready,
    /// The pull request on the host has this commit.
    Open,
    /// The repository's rules refused the change; it cannot be opened.
    Blocked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposalFile {
    pub path: String,
    pub added: u32,
    pub deleted: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proposal {
    pub id: ProposalId,
    pub repository_id: RepositoryId,
    pub branch: String,
    pub task_id: Option<TaskId>,
    pub employee_id: Option<EmployeeId>,
    pub base_branch: String,
    /// What is published: a commit id, never a branch name.
    pub head_commit: String,
    pub title: String,
    pub body: String,
    pub files: Vec<ProposalFile>,
    pub state: ProposalState,
    pub problem: Option<String>,
    pub pr_number: Option<u64>,
    pub pr_url: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// What a finished piece of work proposes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewProposal {
    pub repository_id: RepositoryId,
    pub branch: String,
    pub task_id: Option<TaskId>,
    pub employee_id: Option<EmployeeId>,
    pub base_branch: String,
    pub head_commit: String,
    pub title: String,
    pub body: String,
    pub files: Vec<ProposalFile>,
    /// `Ready` or `Blocked`.
    pub state: ProposalState,
    pub problem: Option<String>,
}

#[derive(Clone)]
pub struct ProposalStore {
    pool: SqlitePool,
}

const COLS: &str = "id, repository_id, branch, task_id, employee_id, base_branch, head_commit, title, body, files, state, problem, pr_number, pr_url, created_at, updated_at";

impl ProposalStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Store the proposal of a branch, replacing its text and commit. The
    /// number and address of a pull request already opened for it are kept.
    pub async fn save(&self, p: &NewProposal) -> Result<Proposal, StorageError> {
        let now = ts(aai_core::now());
        sqlx::query(
            "INSERT INTO git_proposals (id, repository_id, branch, task_id, employee_id, base_branch,
               head_commit, title, body, files, state, problem, created_at, updated_at)
             VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?)
             ON CONFLICT (repository_id, branch) DO UPDATE SET
               task_id=COALESCE(excluded.task_id, task_id),
               employee_id=COALESCE(excluded.employee_id, employee_id),
               base_branch=excluded.base_branch, head_commit=excluded.head_commit,
               title=excluded.title, body=excluded.body, files=excluded.files,
               state=excluded.state, problem=excluded.problem, updated_at=excluded.updated_at",
        )
        .bind(ProposalId::new().to_string())
        .bind(p.repository_id.to_string())
        .bind(&p.branch)
        .bind(p.task_id.map(|t| t.to_string()))
        .bind(p.employee_id.map(|e| e.to_string()))
        .bind(&p.base_branch)
        .bind(&p.head_commit)
        .bind(&p.title)
        .bind(&p.body)
        .bind(serde_json::to_string(&p.files)?)
        .bind(enum_str(&p.state)?)
        .bind(&p.problem)
        .bind(&now)
        .bind(&now)
        .execute(&self.pool)
        .await?;
        self.for_branch(p.repository_id, &p.branch)
            .await?
            .ok_or_else(|| StorageError::Corrupt("a saved proposal vanished".into()))
    }

    /// The pull request has `commit` now. A newer commit saved meanwhile
    /// stays ready.
    pub async fn opened(
        &self,
        id: ProposalId,
        commit: &str,
        number: u64,
        url: &str,
    ) -> Result<(), StorageError> {
        sqlx::query(
            "UPDATE git_proposals SET pr_number=?, pr_url=?, updated_at=?,
               problem=CASE WHEN head_commit=? THEN NULL ELSE problem END,
               state=CASE WHEN head_commit=? THEN 'open' ELSE state END
             WHERE id=?",
        )
        .bind(number as i64)
        .bind(url)
        .bind(ts(aai_core::now()))
        .bind(commit)
        .bind(commit)
        .bind(id.to_string())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Why it could not be opened. It stays as it is otherwise.
    pub async fn set_problem(&self, id: ProposalId, why: &str) -> Result<(), StorageError> {
        sqlx::query("UPDATE git_proposals SET problem=?, updated_at=? WHERE id=?")
            .bind(why)
            .bind(ts(aai_core::now()))
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn get(&self, id: ProposalId) -> Result<Option<Proposal>, StorageError> {
        self.one("id=?", &[&id.to_string()]).await
    }

    pub async fn for_branch(
        &self,
        repo: RepositoryId,
        branch: &str,
    ) -> Result<Option<Proposal>, StorageError> {
        self.one("repository_id=? AND branch=?", &[&repo.to_string(), branch])
            .await
    }

    /// Newest first.
    pub async fn for_task(&self, task: TaskId) -> Result<Vec<Proposal>, StorageError> {
        self.many("task_id=?", &task.to_string(), 20).await
    }

    /// Newest first.
    pub async fn for_repository(
        &self,
        repo: RepositoryId,
        limit: u32,
    ) -> Result<Vec<Proposal>, StorageError> {
        self.many("repository_id=?", &repo.to_string(), limit).await
    }

    async fn one(&self, wher: &str, args: &[&str]) -> Result<Option<Proposal>, StorageError> {
        let sql = format!("SELECT {COLS} FROM git_proposals WHERE {wher}");
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql));
        for a in args {
            q = q.bind(a.to_string());
        }
        let row = q.fetch_optional(&self.pool).await?;
        row.map(|r| from_row(&r)).transpose()
    }

    async fn many(&self, wher: &str, arg: &str, limit: u32) -> Result<Vec<Proposal>, StorageError> {
        let sql = format!(
            "SELECT {COLS} FROM git_proposals WHERE {wher} ORDER BY updated_at DESC LIMIT ?"
        );
        let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(arg)
            .bind(i64::from(limit))
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(from_row).collect()
    }
}

fn from_row(r: &sqlx::sqlite::SqliteRow) -> Result<Proposal, StorageError> {
    Ok(Proposal {
        id: parse_id(r.get("id"), "proposal")?,
        repository_id: parse_id(r.get("repository_id"), "repository")?,
        branch: r.get("branch"),
        task_id: parse_opt_id(r.get("task_id"), "task")?,
        employee_id: parse_opt_id(r.get("employee_id"), "employee")?,
        base_branch: r.get("base_branch"),
        head_commit: r.get("head_commit"),
        title: r.get("title"),
        body: r.get("body"),
        files: serde_json::from_str(r.get("files"))?,
        state: enum_parse(r.get("state"))?,
        problem: r.get("problem"),
        pr_number: r.get::<Option<i64>, _>("pr_number").map(|n| n as u64),
        pr_url: r.get("pr_url"),
        created_at: parse_ts(r.get("created_at"))?,
        updated_at: parse_ts(r.get("updated_at"))?,
    })
}
