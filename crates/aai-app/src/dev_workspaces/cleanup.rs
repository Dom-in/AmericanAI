//! Cleaning up a workspace: its folder is deleted, its branch and commits stay.
//!
//! Whatever is in no commit is lost by that. So the person is shown all of
//! it, compared by raw content and not by what git says ([`folder_changes`]:
//! git can be told to overlook files from inside the folder), and sends the
//! list back. If the folder no longer matches it, nothing is deleted. When
//! what is unsaved cannot be told, nothing is deleted either.
//!
//! If the task goes on later, `WorktreeManager::create` makes the folder
//! again on the kept branch.

use super::{find, is_gone, own_folder};
use crate::AppCore;
use crate::change_audit::ChangeRecord;
use aai_core::id::CompanyId;
use aai_core::{CoreError, CoreResult};
use aai_git::{ManagedWorktree, WorktreeId, WorktreeManager};
use aai_projectkit::actions::{PinnedFile, folder_changes, objects_git};
use aai_security::{Action, Actor, Resource};
use serde::Serialize;
use serde_json::json;
use std::collections::BTreeSet;
use std::path::Path;

/// Something in the folder that is in no commit: cleaning up deletes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UnsavedItem {
    /// A folder ends in `/`.
    pub path: String,
    /// Of the content now; `deleted` for a committed file that is not there.
    pub sha256: String,
    /// Git ignores it (build output, installed packages, local settings).
    pub ignored: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct CleanupPreview {
    /// The branch that stays, with every commit on it.
    pub branch: String,
    pub unsaved: Vec<UnsavedItem>,
    /// Why it cannot be cleaned up now.
    pub blocked: Option<String>,
}

impl AppCore {
    /// What cleaning up would delete that is in no commit. Deletes nothing.
    pub async fn dev_workspace_cleanup_preview(
        &self,
        actor: &Actor,
        company: CompanyId,
        id: WorktreeId,
    ) -> CoreResult<CleanupPreview> {
        self.may_see_files(actor, company).await?;
        let (manager, w) = self.workspace_of(company, id).await?;
        let mut blocked = self.workspace_busy(&w);
        let mut unsaved = Vec::new();
        if blocked.is_none() && !is_gone(&w) {
            match unsaved_in(&manager, &w).await {
                Ok(list) => unsaved = list,
                // What would be lost is not known, so nothing may be deleted.
                Err(e) => blocked = Some(e.to_string()),
            }
        }
        Ok(CleanupPreview {
            branch: w.branch,
            unsaved,
            blocked,
        })
    }

    /// Delete the workspace's folder. `confirmed`: everything
    /// [`Self::dev_workspace_cleanup_preview`] listed as in no commit, each
    /// with its hash; nothing is deleted if the folder holds anything else
    /// by now. The branch and its commits stay. Audited.
    pub async fn dev_workspace_clean_up(
        &self,
        actor: &Actor,
        company: CompanyId,
        id: WorktreeId,
        confirmed: &[PinnedFile],
    ) -> CoreResult<()> {
        if actor.human().is_none() {
            return Err(CoreError::PermissionDenied(
                "workspaces are cleaned up by a signed-in person".into(),
            ));
        }
        self.may_see_files(actor, company).await?;
        let resource = Resource::Approval {
            company: Some(company),
            id: Some(id.to_string()),
        };
        self.security
            .require(actor, Action::ApproveHigh, &resource)
            .await?;
        if self.is_stopped() {
            return Err(CoreError::Conflict(
                "the emergency stop is on; nothing is deleted until you release it".into(),
            ));
        }
        let manager = self.workspace_manager(company)?;
        let w = find(&manager.list_managed().await?, id)?.clone();
        if let Some(why) = self.workspace_busy(&w) {
            return Err(CoreError::Conflict(why));
        }
        if !is_gone(&w) {
            let now: BTreeSet<PinnedFile> = unsaved_in(&manager, &w)
                .await?
                .into_iter()
                .map(|u| PinnedFile {
                    path: u.path,
                    sha256: u.sha256,
                })
                .collect();
            if now != confirmed.iter().cloned().collect() {
                return Err(CoreError::Conflict(
                    "the folder changed since you looked at it, so nothing was deleted; look at it again".into(),
                ));
            }
        }
        // Again: work may have started while the files were read.
        if let Some(why) = self.workspace_busy(&w) {
            return Err(CoreError::Conflict(why));
        }
        let done = manager.clean_up(id).await;
        self.record_change(
            actor,
            ChangeRecord::new("dev_workspace.clean_up", "dev_workspace")
                .id(id)
                .company(company)
                .details(json!({
                    "branch": w.branch,
                    "folder": w.path.display().to_string(),
                    "task_id": w.task_id.map(|t| t.to_string()),
                    "unsaved_files_deleted": confirmed.iter().map(|p| &p.path).collect::<Vec<_>>(),
                    // Some of the files may be gone all the same.
                    "error": done.as_ref().err().map(ToString::to_string),
                })),
        )
        .await;
        Ok(done?)
    }

    /// Why the folder must not be deleted now.
    fn workspace_busy(&self, w: &ManagedWorktree) -> Option<String> {
        if w.task_id.is_some_and(|t| self.is_task_running(t)) {
            return Some("an employee is working on this task; stop the work first".into());
        }
        if !self.repo_action_runs.in_folder(&w.path).is_empty() {
            return Some("something is running in this folder; stop it first".into());
        }
        None
    }
}

/// Everything in the folder that is in no commit of the branch it is on, by
/// content. An error means that this could not be told.
async fn unsaved_in(
    manager: &WorktreeManager,
    w: &ManagedWorktree,
) -> CoreResult<Vec<UnsavedItem>> {
    own_folder(manager, w)?;
    let git = objects_git(&w.repo_root)?;
    let on = git
        .worktree_list()
        .await?
        .into_iter()
        .find(|i| same_folder(&i.path, &w.path));
    let branch = match on {
        // The folder may have been switched to another branch, which stays too.
        Some(i) if i.branch.is_some() => i.branch.unwrap_or_default(),
        // On no branch: commits made there would be lost with the folder.
        Some(i) => {
            let tip = git.rev_parse(&format!("refs/heads/{}", w.branch)).await?;
            let head = i.head.unwrap_or_default();
            if git.merge_base(&head, &tip).await?.as_deref() != Some(head.as_str()) {
                return Err(CoreError::Conflict(format!(
                    "this folder holds commits that are on no branch ({}); put them on a branch first",
                    head.get(..10).unwrap_or(&head)
                )));
            }
            w.branch.clone()
        }
        // Git lost its record of the folder; its files can still be compared.
        None => w.branch.clone(),
    };
    let tip = git.rev_parse(&format!("refs/heads/{branch}")).await?;
    let changes = folder_changes(&w.repo_root, &w.path, &tip).await?;
    if changes.is_empty() {
        return Ok(Vec::new());
    }
    // Only a label: what git ignores is listed and confirmed all the same.
    let ignored = match manager.repo(w).ignored().await {
        Ok(i) => i,
        Err(e) => {
            tracing::warn!(error = %e, "the ignored files of a workspace could not be told apart");
            Vec::new()
        }
    };
    Ok(changes
        .into_iter()
        .map(|c| UnsavedItem {
            ignored: !c.in_commit
                && ignored
                    .iter()
                    .any(|i| *i == c.path || (i.ends_with('/') && c.path.starts_with(i))),
            path: c.path,
            sha256: c.sha256,
        })
        .collect())
}

fn same_folder(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}
