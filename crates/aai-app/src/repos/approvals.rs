//! The owner-approval queue repository sync files into (migration 0053):
//! pushes the company's approval policy holds, and stale-branch cleanups.
//!
//! A person decides each item ([`AppCore::repo_approval_decide`], audited).
//! An approved push is used once: the next sync that makes the same push
//! (same repository, branch, base commit and lease) consumes it.

use aai_core::{CoreError, CoreResult};
use aai_git::RepositoryId;
use aai_storage::sqlx::{self, Row, SqlitePool};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepoApprovalKind {
    Push,
    Cleanup,
}

impl RepoApprovalKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Push => "push",
            Self::Cleanup => "cleanup",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepoApprovalStatus {
    Pending,
    Approved,
    Rejected,
    /// An approved push that a sync has since made.
    Used,
}

impl RepoApprovalStatus {
    fn parse(s: &str) -> CoreResult<Self> {
        Ok(match s {
            "pending" => Self::Pending,
            "approved" => Self::Approved,
            "rejected" => Self::Rejected,
            "used" => Self::Used,
            other => {
                return Err(CoreError::Internal(format!(
                    "unknown repository approval status '{other}'"
                )));
            }
        })
    }
}

/// One item of the queue, as the Repositories screen shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RepoApproval {
    pub id: String,
    pub kind: RepoApprovalKind,
    pub repository_id: RepositoryId,
    /// Plain text written by this module; branch names in it come from the repository.
    pub summary: String,
    /// The push request or cleanup request it is about.
    pub subject: serde_json::Value,
    pub status: RepoApprovalStatus,
    pub requested_at: DateTime<Utc>,
    pub decided_by: Option<String>,
    pub decided_at: Option<DateTime<Utc>>,
}

#[derive(Clone)]
pub(crate) struct ApprovalStore {
    pool: SqlitePool,
}

fn storage(e: sqlx::Error) -> CoreError {
    CoreError::from(aai_storage::StorageError::from(e))
}

const COLS: &str =
    "id, kind, repository_id, subject, summary, status, requested_at, decided_by, decided_at";

fn row_to(r: &sqlx::sqlite::SqliteRow) -> CoreResult<RepoApproval> {
    let kind = match r.get::<String, _>("kind").as_str() {
        "push" => RepoApprovalKind::Push,
        _ => RepoApprovalKind::Cleanup,
    };
    let repo: String = r.get("repository_id");
    let ts = |s: Option<String>| -> CoreResult<Option<DateTime<Utc>>> {
        s.map(|s| aai_storage::parse_ts(&s).map_err(CoreError::from))
            .transpose()
    };
    Ok(RepoApproval {
        id: r.get("id"),
        kind,
        repository_id: repo
            .parse()
            .map_err(|_| CoreError::Internal(format!("bad repository id '{repo}'")))?,
        summary: r.get("summary"),
        subject: serde_json::from_str(&r.get::<String, _>("subject"))
            .map_err(|e| CoreError::Internal(format!("bad approval subject: {e}")))?,
        status: RepoApprovalStatus::parse(&r.get::<String, _>("status"))?,
        requested_at: ts(Some(r.get("requested_at")))?.unwrap_or_default(),
        decided_by: r.get("decided_by"),
        decided_at: ts(r.get("decided_at"))?,
    })
}

impl ApprovalStore {
    pub(crate) fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// File a request, or return the pending one with the same key.
    pub(crate) async fn request(
        &self,
        kind: RepoApprovalKind,
        repo: RepositoryId,
        key: &str,
        subject: &serde_json::Value,
        summary: &str,
    ) -> CoreResult<String> {
        let existing: Option<String> = sqlx::query_scalar(
            "SELECT id FROM repo_sync_approvals
             WHERE repository_id=? AND kind=? AND subject_key=? AND status='pending'",
        )
        .bind(repo.to_string())
        .bind(kind.as_str())
        .bind(key)
        .fetch_optional(&self.pool)
        .await
        .map_err(storage)?;
        if let Some(id) = existing {
            return Ok(id);
        }
        let id = uuid::Uuid::now_v7().to_string();
        sqlx::query(
            "INSERT INTO repo_sync_approvals
             (id, kind, repository_id, subject_key, subject, summary, status, requested_at)
             VALUES (?, ?, ?, ?, ?, ?, 'pending', ?)",
        )
        .bind(&id)
        .bind(kind.as_str())
        .bind(repo.to_string())
        .bind(key)
        .bind(subject.to_string())
        .bind(summary)
        .bind(aai_storage::ts(aai_core::now()))
        .execute(&self.pool)
        .await
        .map_err(storage)?;
        Ok(id)
    }

    /// Consume an approved push with this key, if there is one.
    pub(crate) async fn take_approved(&self, repo: RepositoryId, key: &str) -> CoreResult<bool> {
        let done = sqlx::query(
            "UPDATE repo_sync_approvals SET status='used'
             WHERE id = (SELECT id FROM repo_sync_approvals
                         WHERE repository_id=? AND kind='push' AND subject_key=? AND status='approved'
                         ORDER BY decided_at LIMIT 1)",
        )
        .bind(repo.to_string())
        .bind(key)
        .execute(&self.pool)
        .await
        .map_err(storage)?;
        Ok(done.rows_affected() == 1)
    }

    pub(crate) async fn status(&self, id: &str) -> CoreResult<Option<RepoApprovalStatus>> {
        let s: Option<String> =
            sqlx::query_scalar("SELECT status FROM repo_sync_approvals WHERE id=?")
                .bind(id)
                .fetch_optional(&self.pool)
                .await
                .map_err(storage)?;
        s.as_deref().map(RepoApprovalStatus::parse).transpose()
    }

    pub(crate) async fn get(&self, id: &str) -> CoreResult<RepoApproval> {
        let r = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM repo_sync_approvals WHERE id=?"
        )))
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(storage)?
        .ok_or_else(|| CoreError::not_found("repository approval", id))?;
        row_to(&r)
    }

    /// Pending items first, then the most recent decisions; at most `limit`.
    pub(crate) async fn list(
        &self,
        repo: RepositoryId,
        limit: u32,
    ) -> CoreResult<Vec<RepoApproval>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM repo_sync_approvals WHERE repository_id=?
             ORDER BY (status='pending') DESC, requested_at DESC LIMIT ?"
        )))
        .bind(repo.to_string())
        .bind(i64::from(limit.clamp(1, 200)))
        .fetch_all(&self.pool)
        .await
        .map_err(storage)?;
        rows.iter().map(row_to).collect()
    }

    /// Decide a pending item; `false` when it was no longer pending.
    pub(crate) async fn decide(&self, id: &str, approve: bool, by: &str) -> CoreResult<bool> {
        let done = sqlx::query(
            "UPDATE repo_sync_approvals SET status=?, decided_by=?, decided_at=?
             WHERE id=? AND status='pending'",
        )
        .bind(if approve { "approved" } else { "rejected" })
        .bind(by)
        .bind(aai_storage::ts(aai_core::now()))
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(storage)?;
        Ok(done.rows_affected() == 1)
    }
}
