//! Stale-branch cleanup: the owner asks, an approval item is filed, and only
//! after approval are branches deleted. Every execution is recorded.

use crate::error::{SyncError, SyncResult, clip};
use crate::guard::CleanupApproval;
use crate::model::ActorRecord;
use crate::model::require_person;
use crate::service::RepoSync;
use aai_git::RepositoryId;
use aai_security::Actor;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CleanupStatus {
    PendingApproval,
    Approved,
}

/// The owner asked to delete stale branches; nothing is deleted yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CleanupRequest {
    pub request_id: String,
    pub branches: Vec<String>,
    pub status: CleanupStatus,
}

/// What happened to one branch when an approved request was carried out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchCleanup {
    pub branch: String,
    pub local_deleted: bool,
    /// Deleted on `origin` (through aai-git, which refuses the default and
    /// protected branches).
    #[serde(default)]
    pub remote_deleted: bool,
    /// Present on the remote and left there: the remote deletion failed
    /// (the reason is in `skipped`).
    pub remote_left: bool,
    /// Why the branch was skipped (no longer stale, a worktree uses it, ...).
    pub skipped: Option<String>,
}

/// Audit-ready record of an executed cleanup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CleanupResult {
    pub request_id: String,
    pub repository_id: RepositoryId,
    pub actor: ActorRecord,
    pub branches: Vec<BranchCleanup>,
    pub at: DateTime<Utc>,
}

impl RepoSync {
    /// Ask to delete stale agent branches. Refuses branches that are not
    /// stale (PR merged or closed) or that a worktree still uses.
    pub async fn request_branch_cleanup(
        &self,
        repo_id: RepositoryId,
        branches: &[String],
        actor: &Actor,
    ) -> SyncResult<CleanupRequest> {
        let actor = require_person(actor)?;
        if branches.is_empty() {
            return Err(SyncError::invalid("no branches chosen"));
        }
        let repo = self.git.get_repository(repo_id).await?;
        let stale = self.stale_branches_of(&repo).await?;
        for b in branches {
            match stale.iter().find(|s| &s.branch == b) {
                None => {
                    return Err(SyncError::invalid(format!(
                        "'{b}' is not a stale agent branch (its PR is not merged or closed)"
                    )));
                }
                Some(s) if s.has_active_worktree => {
                    return Err(SyncError::invalid(format!("a worktree still uses '{b}'")));
                }
                Some(_) => {}
            }
        }
        let mut list = branches.to_vec();
        list.sort();
        list.dedup();
        let ticket = self
            .guard
            .request_cleanup_approval(&CleanupApproval {
                repository_id: repo_id,
                repository: repo.full_name(),
                branches: list.clone(),
                requested_by: actor.clone(),
            })
            .await?;
        let id = uuid::Uuid::now_v7();
        self.store
            .insert_cleanup(id, repo_id, &list, &ticket.id, &actor, aai_core::now())
            .await?;
        Ok(CleanupRequest {
            request_id: id.to_string(),
            branches: list,
            status: if ticket.approved {
                CleanupStatus::Approved
            } else {
                CleanupStatus::PendingApproval
            },
        })
    }

    /// The cleanup request (not yet carried out) that waits on approval item
    /// `approval_id`, so the application can carry it out once approved.
    pub async fn cleanup_request_for_approval(
        &self,
        approval_id: &str,
    ) -> SyncResult<Option<String>> {
        self.store.open_cleanup_for_approval(approval_id).await
    }

    /// Carry out an approved cleanup request, once. Each branch is checked
    /// again first; local branches are deleted, remote ones are reported.
    pub async fn execute_branch_cleanup(
        &self,
        request_id: &str,
        actor: &Actor,
    ) -> SyncResult<CleanupResult> {
        let actor = require_person(actor)?;
        let id: uuid::Uuid = request_id
            .parse()
            .map_err(|_| SyncError::invalid("not a cleanup request id"))?;
        let stored = self.store.cleanup(id).await?;
        if stored.executed {
            return Err(SyncError::Busy(
                "this cleanup request was already carried out".into(),
            ));
        }
        if !self.guard.approval_granted(&stored.approval_id).await? {
            return Err(SyncError::NotAuthorised(
                "the cleanup request has not been approved".into(),
            ));
        }
        if self.guard.emergency_stopped() {
            return Err(SyncError::EmergencyStop);
        }
        let repo = self.git.get_repository(stored.repository_id).await?;
        let clone = self.clone_of(&repo).await?;
        let current = clone.current_branch().await?;
        let stale = self.stale_branches_of(&repo).await?;
        let mut results = Vec::new();
        for b in &stored.branches {
            let mut r = BranchCleanup {
                branch: b.clone(),
                local_deleted: false,
                remote_deleted: false,
                remote_left: false,
                skipped: None,
            };
            match stale.iter().find(|s| &s.branch == b) {
                None => r.skipped = Some("no longer stale or already gone".into()),
                Some(s) if s.has_active_worktree => r.skipped = Some("a worktree uses it".into()),
                Some(_) if current.as_deref() == Some(b.as_str()) => {
                    r.skipped = Some("checked out in the clone".into())
                }
                Some(s) => {
                    if s.local {
                        match clone.delete_branch(b, true).await {
                            Ok(()) => r.local_deleted = true,
                            Err(e) => r.skipped = Some(clip(&e.to_string(), 300)),
                        }
                    }
                    if s.on_remote {
                        match self.git.delete_remote_branch(&repo, clone.dir(), b).await {
                            Ok(()) => r.remote_deleted = true,
                            Err(e) => {
                                r.remote_left = true;
                                r.skipped =
                                    Some(clip(&format!("the remote branch was left: {e}"), 300));
                            }
                        }
                    }
                }
            }
            results.push(r);
        }
        let at = aai_core::now();
        let result = CleanupResult {
            request_id: request_id.to_string(),
            repository_id: stored.repository_id,
            actor: actor.clone(),
            branches: results,
            at,
        };
        if !self
            .store
            .finish_cleanup(id, &actor, &serde_json::to_string(&result)?, at)
            .await?
        {
            return Err(SyncError::Busy(
                "this cleanup request was carried out concurrently".into(),
            ));
        }
        Ok(result)
    }
}
