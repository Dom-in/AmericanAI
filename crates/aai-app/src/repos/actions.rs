//! Owner actions on repository sync and CI watch. Each takes the session's
//! actor, checks the role, calls the service and records the change in the
//! audit trail.

use super::{RepoApproval, RepoApprovalKind, ci_err, parse_repo, sync_err};
use crate::AppCore;
use crate::change_audit::ChangeRecord;
use aai_ciwatch::WatchSettings;
use aai_core::{CoreError, CoreResult};
use aai_git::RepositoryId;
use aai_reposync::{
    BranchAssignmentRecord, CleanupRequest, CleanupResult, RetargetConfirmation, SettingsChange,
    SettingsPatch, SyncRun,
};
use aai_security::{Action, Actor, Resource};
use serde::Serialize;
use serde_json::json;

/// A decided approval, and what was done because of it: an approved cleanup
/// is carried out, an approved push is made by a sync started at once.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RepoApprovalOutcome {
    pub approval: RepoApproval,
    pub cleanup: Option<CleanupResult>,
    pub sync: Option<SyncRun>,
    /// Why the follow-up (cleanup or sync) did not finish; the decision stands.
    pub follow_up_error: Option<String>,
}

impl AppCore {
    // ---- owner actions (audited) -------------------------------------------------

    pub async fn repo_sync_set_settings(
        &self,
        actor: &Actor,
        repo: RepositoryId,
        patch: SettingsPatch,
    ) -> CoreResult<SettingsChange> {
        self.require_repo_owner(actor).await?;
        let change = self
            .repos
            .sync
            .set_settings(repo, patch, actor)
            .await
            .map_err(sync_err)?;
        self.record_change(
            actor,
            ChangeRecord::new("repo_sync.settings.set", "repository")
                .id(repo)
                .details(json!({
                    "repository": change.repository,
                    "before": change.before,
                    "after": change.after,
                    "left_on_previous_branch": change.left_on_previous_branch,
                })),
        )
        .await;
        if change.after.selected_for_agents
            && let Err(e) = self.start_waiting_for_repository().await
        {
            tracing::warn!(error = %e, "tasks waiting for a repository could not be started");
        }
        Ok(change)
    }

    pub async fn repo_sync_settings_set(
        &self,
        actor: &Actor,
        repo: &str,
        patch: SettingsPatch,
    ) -> CoreResult<SettingsChange> {
        self.repo_sync_set_settings(actor, parse_repo(repo)?, patch)
            .await
    }

    pub async fn repo_sync_confirm_retarget(
        &self,
        actor: &Actor,
        repo: &str,
        branches: &[String],
    ) -> CoreResult<RetargetConfirmation> {
        self.require_repo_owner(actor).await?;
        let id = parse_repo(repo)?;
        let c = self
            .repos
            .sync
            .confirm_retarget(id, branches, actor)
            .await
            .map_err(sync_err)?;
        self.record_change(
            actor,
            ChangeRecord::new("repo_sync.retarget.confirm", "repository")
                .id(id)
                .details(serde_json::to_value(&c).unwrap_or_default()),
        )
        .await;
        Ok(c)
    }

    /// "Sync now". Respects the emergency stop (the sync refuses).
    pub async fn repo_sync_now(&self, actor: &Actor, repo: &str) -> CoreResult<SyncRun> {
        self.require_repo_owner(actor).await?;
        let id = parse_repo(repo)?;
        let run = self
            .repos
            .sync
            .sync_now(id, actor)
            .await
            .map_err(sync_err)?;
        self.record_change(
            actor,
            ChangeRecord::new("repo_sync.sync_now", "repository")
                .id(id)
                .details(json!({ "run": run.id, "base_sha": run.base_sha })),
        )
        .await;
        Ok(run)
    }

    pub async fn repo_sync_assign_branch(
        &self,
        actor: &Actor,
        repo: &str,
        branch: &str,
        task: aai_core::id::TaskId,
        employee: aai_core::id::EmployeeId,
    ) -> CoreResult<BranchAssignmentRecord> {
        self.require_repo_owner(actor).await?;
        let id = parse_repo(repo)?;
        let r = self
            .repos
            .sync
            .assign_branch(id, branch, task, employee, actor)
            .await
            .map_err(sync_err)?;
        self.record_branch_assignment(actor, &r).await;
        Ok(r)
    }

    pub async fn repo_sync_release_branch(
        &self,
        actor: &Actor,
        repo: &str,
        branch: &str,
    ) -> CoreResult<BranchAssignmentRecord> {
        self.require_repo_owner(actor).await?;
        let id = parse_repo(repo)?;
        let r = self
            .repos
            .sync
            .release_branch(id, branch, actor)
            .await
            .map_err(sync_err)?;
        self.record_branch_assignment(actor, &r).await;
        Ok(r)
    }

    async fn record_branch_assignment(&self, actor: &Actor, r: &BranchAssignmentRecord) {
        let action = if r.assigned {
            "repo_sync.branch.assign"
        } else {
            "repo_sync.branch.release"
        };
        self.record_change(
            actor,
            ChangeRecord::new(action, "repository")
                .id(r.repository_id)
                .details(serde_json::to_value(r).unwrap_or_default()),
        )
        .await;
    }

    /// Ask to delete stale agent branches: files an approval item; deletes nothing.
    pub async fn repo_sync_request_cleanup(
        &self,
        actor: &Actor,
        repo: &str,
        branches: &[String],
    ) -> CoreResult<CleanupRequest> {
        self.require_repo_owner(actor).await?;
        let id = parse_repo(repo)?;
        let r = self
            .repos
            .sync
            .request_branch_cleanup(id, branches, actor)
            .await
            .map_err(sync_err)?;
        self.record_change(
            actor,
            ChangeRecord::new("repo_sync.cleanup.request", "repository")
                .id(id)
                .details(json!({ "request_id": r.request_id, "branches": r.branches })),
        )
        .await;
        Ok(r)
    }

    /// Carry out an approved cleanup request (once).
    pub async fn repo_sync_execute_cleanup(
        &self,
        actor: &Actor,
        request_id: &str,
    ) -> CoreResult<CleanupResult> {
        self.require_repo_owner(actor).await?;
        let r = self
            .repos
            .sync
            .execute_branch_cleanup(request_id, actor)
            .await
            .map_err(sync_err)?;
        self.record_change(
            actor,
            ChangeRecord::new("repo_sync.cleanup.execute", "repository")
                .id(r.repository_id)
                .details(serde_json::to_value(&r).unwrap_or_default()),
        )
        .await;
        Ok(r)
    }

    /// Approve or reject an item of the repository approval queue. Approving
    /// needs the high-risk approval permission. An approved cleanup is
    /// carried out and an approved push made (by a sync) right away.
    ///
    /// Approving is refused while the emergency stop is engaged: the item
    /// stays waiting, so the next sync after the release cannot push on a
    /// decision taken under the stop. Rejecting stays possible.
    pub async fn repo_approval_decide(
        &self,
        actor: &Actor,
        approval_id: &str,
        approve: bool,
    ) -> CoreResult<RepoApprovalOutcome> {
        if approve {
            self.ensure_running()?;
        }
        let Actor::Human(human) = actor else {
            return Err(CoreError::PermissionDenied(
                "approvals are decided by a signed-in person".into(),
            ));
        };
        let item = self.repos.approvals.get(approval_id).await?;
        let action = if approve {
            Action::ApproveHigh
        } else {
            Action::ApprovalReject
        };
        self.security
            .require(
                actor,
                action,
                &Resource::Approval {
                    company: None,
                    id: Some(item.id.clone()),
                },
            )
            .await?;
        if !self
            .repos
            .approvals
            .decide(approval_id, approve, &human.user_id().to_string())
            .await?
        {
            return Err(CoreError::Conflict(
                "this approval was already decided".into(),
            ));
        }
        self.record_change(
            actor,
            ChangeRecord::new(
                if approve {
                    "repo_sync.approval.approve"
                } else {
                    "repo_sync.approval.reject"
                },
                "repository_approval",
            )
            .id(&item.id)
            .details(json!({
                "kind": item.kind,
                "repository_id": item.repository_id,
                "summary": item.summary,
            })),
        )
        .await;
        let mut outcome = RepoApprovalOutcome {
            approval: self.repos.approvals.get(approval_id).await?,
            cleanup: None,
            sync: None,
            follow_up_error: None,
        };
        if !approve {
            return Ok(outcome);
        }
        match item.kind {
            RepoApprovalKind::Cleanup => {
                let request = self
                    .repos
                    .sync
                    .cleanup_request_for_approval(approval_id)
                    .await
                    .map_err(sync_err)?;
                match request {
                    Some(r) => match self.repo_sync_execute_cleanup(actor, &r).await {
                        Ok(done) => outcome.cleanup = Some(done),
                        Err(e) => outcome.follow_up_error = Some(e.to_string()),
                    },
                    None => {
                        outcome.follow_up_error =
                            Some("no cleanup request waits on this approval".into())
                    }
                }
            }
            RepoApprovalKind::Push => {
                let repo = item.repository_id.to_string();
                match self.repo_sync_now(actor, &repo).await {
                    Ok(run) => outcome.sync = Some(run),
                    Err(e) => outcome.follow_up_error = Some(e.to_string()),
                }
            }
        }
        Ok(outcome)
    }

    pub async fn ci_watch_settings_set(
        &self,
        actor: &Actor,
        repo: &str,
        settings: WatchSettings,
    ) -> CoreResult<WatchSettings> {
        self.require_repo_owner(actor).await?;
        if !(1..=10).contains(&settings.max_fix_attempts) {
            return Err(CoreError::Invalid(
                "the fix-attempt cap must be between 1 and 10".into(),
            ));
        }
        let id = parse_repo(repo)?;
        let before = self.repos.ci.store().settings(id).await.map_err(ci_err)?;
        self.repos
            .ci
            .set_settings(id, settings, aai_core::now())
            .await
            .map_err(ci_err)?;
        self.record_change(
            actor,
            ChangeRecord::new("ci_watch.settings.set", "repository")
                .id(id)
                .details(json!({ "before": before, "after": settings })),
        )
        .await;
        self.repos.ci.store().settings(id).await.map_err(ci_err)
    }
}
