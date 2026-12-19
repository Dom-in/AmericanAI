//! Owner-confirmed PR retargets and owner-assigned existing branches.

use super::{Store, parse_id};
use crate::error::{SyncError, SyncResult};
use crate::model::{ActorRecord, OpenAgentBranch};
use aai_core::id::{EmployeeId, TaskId};
use aai_git::RepositoryId;
use aai_storage::ts;
use chrono::{DateTime, Utc};
use sqlx::Row;
use std::collections::HashMap;

/// A confirmed move of a branch/PR from one work branch to another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Retarget {
    pub pr_number: Option<u64>,
    pub from: String,
    pub to: String,
    pub done: bool,
}

/// An existing branch the owner assigned to a task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchAssignment {
    pub branch: String,
    pub task_id: TaskId,
    pub employee_id: EmployeeId,
}

fn pr_col(n: Option<u64>) -> Option<i64> {
    n.map(|n| i64::try_from(n).unwrap_or(i64::MAX))
}

impl Store {
    pub(crate) async fn confirm_retargets(
        &self,
        repo: RepositoryId,
        branches: &[OpenAgentBranch],
        to: &str,
        actor: &ActorRecord,
        at: DateTime<Utc>,
    ) -> SyncResult<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        for b in branches {
            sqlx::query(
                "INSERT INTO repo_sync_retargets (repository_id, branch, pr_number, from_branch, to_branch, confirmed_by_user, confirmed_by_session, confirmed_at, done_at)
                 VALUES (?,?,?,?,?,?,?,?,NULL)
                 ON CONFLICT (repository_id, branch) DO UPDATE SET pr_number=excluded.pr_number,
                   from_branch=excluded.from_branch, to_branch=excluded.to_branch,
                   confirmed_by_user=excluded.confirmed_by_user, confirmed_by_session=excluded.confirmed_by_session,
                   confirmed_at=excluded.confirmed_at, done_at=NULL",
            )
            .bind(repo.to_string())
            .bind(&b.branch)
            .bind(pr_col(b.pr_number))
            .bind(&b.base_branch)
            .bind(to)
            .bind(&actor.user)
            .bind(&actor.session)
            .bind(ts(at))
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub(crate) async fn retargets(
        &self,
        repo: RepositoryId,
    ) -> SyncResult<HashMap<String, Retarget>> {
        let rows = sqlx::query(
            "SELECT branch, pr_number, from_branch, to_branch, done_at FROM repo_sync_retargets WHERE repository_id=?",
        )
        .bind(repo.to_string())
        .fetch_all(&self.pool)
        .await?;
        let mut out = HashMap::with_capacity(rows.len());
        for r in rows {
            let pr: Option<i64> = r.try_get("pr_number")?;
            let done: Option<String> = r.try_get("done_at")?;
            out.insert(
                r.try_get("branch")?,
                Retarget {
                    pr_number: pr.and_then(|n| u64::try_from(n).ok()),
                    from: r.try_get("from_branch")?,
                    to: r.try_get("to_branch")?,
                    done: done.is_some(),
                },
            );
        }
        Ok(out)
    }

    pub(crate) async fn mark_retarget_done(
        &self,
        repo: RepositoryId,
        branch: &str,
        at: DateTime<Utc>,
    ) -> SyncResult<()> {
        sqlx::query("UPDATE repo_sync_retargets SET done_at=? WHERE repository_id=? AND branch=?")
            .bind(ts(at))
            .bind(repo.to_string())
            .bind(branch)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Assign `branch` to a task. Refused while another task holds it.
    pub(crate) async fn assign_branch(
        &self,
        repo: RepositoryId,
        a: &BranchAssignment,
        actor: &ActorRecord,
        at: DateTime<Utc>,
    ) -> SyncResult<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let held: Option<String> = sqlx::query_scalar(
            "SELECT task_id FROM repo_sync_branch_assignments WHERE repository_id=? AND branch=?",
        )
        .bind(repo.to_string())
        .bind(&a.branch)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(t) = held
            && t != a.task_id.to_string()
        {
            return Err(SyncError::Busy(format!(
                "branch '{}' is already assigned to task {t}",
                a.branch
            )));
        }
        sqlx::query(
            "INSERT INTO repo_sync_branch_assignments (repository_id, branch, task_id, employee_id, assigned_by_user, assigned_by_session, assigned_at)
             VALUES (?,?,?,?,?,?,?)
             ON CONFLICT (repository_id, branch) DO UPDATE SET employee_id=excluded.employee_id,
               assigned_by_user=excluded.assigned_by_user, assigned_by_session=excluded.assigned_by_session,
               assigned_at=excluded.assigned_at",
        )
        .bind(repo.to_string())
        .bind(&a.branch)
        .bind(a.task_id.to_string())
        .bind(a.employee_id.to_string())
        .bind(&actor.user)
        .bind(&actor.session)
        .bind(ts(at))
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub(crate) async fn release_branch(
        &self,
        repo: RepositoryId,
        branch: &str,
    ) -> SyncResult<bool> {
        Ok(sqlx::query(
            "DELETE FROM repo_sync_branch_assignments WHERE repository_id=? AND branch=?",
        )
        .bind(repo.to_string())
        .bind(branch)
        .execute(&self.pool)
        .await?
        .rows_affected()
            > 0)
    }

    pub(crate) async fn assignment(
        &self,
        repo: RepositoryId,
        branch: &str,
    ) -> SyncResult<Option<BranchAssignment>> {
        let row = sqlx::query(
            "SELECT task_id, employee_id FROM repo_sync_branch_assignments WHERE repository_id=? AND branch=?",
        )
        .bind(repo.to_string())
        .bind(branch)
        .fetch_optional(&self.pool)
        .await?;
        row.map(|r| {
            let task: String = r.try_get("task_id")?;
            let employee: String = r.try_get("employee_id")?;
            Ok(BranchAssignment {
                branch: branch.to_string(),
                task_id: parse_id("task", &task)?,
                employee_id: parse_id("employee", &employee)?,
            })
        })
        .transpose()
    }
}
