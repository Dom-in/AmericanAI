use super::parse_id;
use crate::actor::Actor;
use crate::merge_gate::{MergeWait, TaskPrState, TaskPullRequest};
use aai_core::id::{CompanyId, ProjectId, TaskId};
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};

/// The merge rule, the waits (migration 0093) and a read-only view of the
/// pull requests `aai-git` recorded for a task (`git_trace`). Row mapping
/// only; the rules are in `service::merge`.
#[derive(Clone)]
pub struct MergeRepo {
    pool: SqlitePool,
}

/// A wait as stored, with the review it belongs to.
pub struct WaitRow {
    pub wait: MergeWait,
    pub review_since: String,
}

/// The key tying a wait to one review of the task.
pub fn review_key(status_changed_at: Option<DateTime<Utc>>) -> String {
    status_changed_at.map(ts).unwrap_or_default()
}

fn opt_ts(r: &SqliteRow, col: &str) -> Result<Option<DateTime<Utc>>, StorageError> {
    r.try_get::<Option<String>, _>(col)?
        .map(|s| parse_ts(&s))
        .transpose()
}

fn row_to_pr(r: &SqliteRow) -> Result<TaskPullRequest, StorageError> {
    let state = match r.try_get::<Option<String>, _>("pr_state")?.as_deref() {
        Some("merged") => TaskPrState::Merged,
        Some("closed") => TaskPrState::Closed,
        // Numbered but not known to be merged or closed (also a new draft
        // prepared on a branch that already had one): not merged.
        _ => TaskPrState::Open,
    };
    let (owner, name): (String, String) = (r.try_get("owner")?, r.try_get("name")?);
    Ok(TaskPullRequest {
        trace_id: r.try_get("id")?,
        repository: format!("{owner}/{name}"),
        number: r.try_get::<i64, _>("pr_number")? as u64,
        url: r.try_get("pr_url")?,
        state,
        merged_at: opt_ts(r, "merged_at")?,
        last_checked_at: opt_ts(r, "last_checked_at")?,
        last_error: r.try_get("last_error")?,
    })
}

fn row_to_wait(r: &SqliteRow) -> Result<WaitRow, StorageError> {
    Ok(WaitRow {
        wait: MergeWait {
            task: parse_id(&r.try_get::<String, _>("task_id")?, "task")?,
            accepted_by: serde_json::from_str::<Actor>(&r.try_get::<String, _>("accepted_by")?)?,
            since: parse_ts(&r.try_get::<String, _>("created_at")?)?,
        },
        review_since: r.try_get("review_since")?,
    })
}

impl MergeRepo {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// The stored rule, or `None` when the owner never chose.
    pub async fn rule(&self, project: ProjectId) -> Result<Option<bool>, StorageError> {
        Ok(
            sqlx::query_scalar("SELECT required FROM project_merge_rules WHERE project_id=?")
                .bind(project.to_string())
                .fetch_optional(&self.pool)
                .await?,
        )
    }

    pub async fn set_rule(
        &self,
        project: ProjectId,
        required: bool,
        at: DateTime<Utc>,
    ) -> Result<(), StorageError> {
        sqlx::query(
            "INSERT INTO project_merge_rules (project_id, required, updated_at) VALUES (?,?,?)
             ON CONFLICT(project_id) DO UPDATE SET required=excluded.required, updated_at=excluded.updated_at",
        )
        .bind(project.to_string())
        .bind(required)
        .bind(ts(at))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Every pull request recorded for the task, oldest first.
    pub async fn pull_requests(&self, task: TaskId) -> Result<Vec<TaskPullRequest>, StorageError> {
        sqlx::query(
            "SELECT t.id, t.pr_number, t.pr_url, t.pr_state, t.merged_at, r.owner, r.name,
                    c.last_checked_at, c.last_error
             FROM git_trace t
             JOIN git_repositories r ON r.id = t.repository_id
             LEFT JOIN git_pr_checks c ON c.trace_id = t.id
             WHERE t.task_id = ? AND t.pr_number IS NOT NULL
             ORDER BY t.created_at, t.id",
        )
        .bind(task.to_string())
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(row_to_pr)
        .collect()
    }

    pub async fn put_wait(
        &self,
        task: TaskId,
        review_since: &str,
        accepted_by: Actor,
        at: DateTime<Utc>,
    ) -> Result<(), StorageError> {
        sqlx::query(
            "INSERT INTO task_merge_waits (task_id, review_since, accepted_by, created_at) VALUES (?,?,?,?)
             ON CONFLICT(task_id) DO UPDATE SET review_since=excluded.review_since,
               accepted_by=excluded.accepted_by, created_at=excluded.created_at",
        )
        .bind(task.to_string())
        .bind(review_since)
        .bind(serde_json::to_string(&accepted_by)?)
        .bind(ts(at))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn wait(&self, task: TaskId) -> Result<Option<WaitRow>, StorageError> {
        sqlx::query("SELECT * FROM task_merge_waits WHERE task_id=?")
            .bind(task.to_string())
            .fetch_optional(&self.pool)
            .await?
            .as_ref()
            .map(row_to_wait)
            .transpose()
    }

    pub async fn delete_wait(&self, task: TaskId) -> Result<(), StorageError> {
        sqlx::query("DELETE FROM task_merge_waits WHERE task_id=?")
            .bind(task.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Every stored wait, current or stale.
    pub async fn all_waits(&self) -> Result<Vec<WaitRow>, StorageError> {
        sqlx::query("SELECT * FROM task_merge_waits ORDER BY created_at")
            .fetch_all(&self.pool)
            .await?
            .iter()
            .map(row_to_wait)
            .collect()
    }

    /// Waits whose task is still in the review it was accepted in.
    pub async fn current_waits(
        &self,
        company: Option<CompanyId>,
    ) -> Result<Vec<MergeWait>, StorageError> {
        let company = company.map(|c| c.to_string());
        sqlx::query(
            "SELECT w.* FROM task_merge_waits w JOIN tasks t ON t.id = w.task_id
             WHERE t.status = 'reviewing' AND COALESCE(t.status_changed_at, '') = w.review_since
               AND (?1 IS NULL OR t.company_id = ?1)
             ORDER BY w.created_at",
        )
        .bind(company)
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(|r| row_to_wait(r).map(|w| w.wait))
        .collect()
    }
}
