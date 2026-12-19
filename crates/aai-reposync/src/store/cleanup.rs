//! Stale-branch cleanup requests and their execution record.

use super::{Store, parse_id};
use crate::error::{SyncError, SyncResult};
use crate::model::ActorRecord;
use aai_git::RepositoryId;
use aai_storage::ts;
use chrono::{DateTime, Utc};
use sqlx::Row;

pub(crate) struct StoredCleanup {
    pub repository_id: RepositoryId,
    pub branches: Vec<String>,
    pub approval_id: String,
    pub executed: bool,
}

impl Store {
    pub(crate) async fn insert_cleanup(
        &self,
        id: uuid::Uuid,
        repo: RepositoryId,
        branches: &[String],
        approval_id: &str,
        actor: &ActorRecord,
        at: DateTime<Utc>,
    ) -> SyncResult<()> {
        sqlx::query(
            "INSERT INTO repo_sync_cleanups (id, repository_id, branches, approval_id, requested_by_user, requested_by_session, requested_at)
             VALUES (?,?,?,?,?,?,?)",
        )
        .bind(id.to_string())
        .bind(repo.to_string())
        .bind(serde_json::to_string(branches)?)
        .bind(approval_id)
        .bind(&actor.user)
        .bind(&actor.session)
        .bind(ts(at))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// The newest request filed under `approval_id` that was not carried out yet.
    pub(crate) async fn open_cleanup_for_approval(
        &self,
        approval_id: &str,
    ) -> SyncResult<Option<String>> {
        Ok(sqlx::query_scalar(
            "SELECT id FROM repo_sync_cleanups WHERE approval_id=? AND executed_at IS NULL
             ORDER BY requested_at DESC LIMIT 1",
        )
        .bind(approval_id)
        .fetch_optional(&self.pool)
        .await?)
    }

    pub(crate) async fn cleanup(&self, id: uuid::Uuid) -> SyncResult<StoredCleanup> {
        let r = sqlx::query(
            "SELECT repository_id, branches, approval_id, executed_at FROM repo_sync_cleanups WHERE id=?",
        )
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?
        .ok_or_else(|| SyncError::not_found("cleanup request", id))?;
        let repo: String = r.try_get("repository_id")?;
        let branches: String = r.try_get("branches")?;
        let executed: Option<String> = r.try_get("executed_at")?;
        Ok(StoredCleanup {
            repository_id: parse_id("repository", &repo)?,
            branches: serde_json::from_str(&branches)?,
            approval_id: r.try_get("approval_id")?,
            executed: executed.is_some(),
        })
    }

    /// Mark executed exactly once; false when another call got there first.
    pub(crate) async fn finish_cleanup(
        &self,
        id: uuid::Uuid,
        actor: &ActorRecord,
        result_json: &str,
        at: DateTime<Utc>,
    ) -> SyncResult<bool> {
        Ok(sqlx::query(
            "UPDATE repo_sync_cleanups SET executed_by_user=?, executed_by_session=?, executed_at=?, result=?
             WHERE id=? AND executed_at IS NULL",
        )
        .bind(&actor.user)
        .bind(&actor.session)
        .bind(ts(at))
        .bind(result_json)
        .bind(id.to_string())
        .execute(&self.pool)
        .await?
        .rows_affected()
            == 1)
    }
}
