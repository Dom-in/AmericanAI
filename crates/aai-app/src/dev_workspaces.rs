//! Development workspaces: the copies of a repository employees work in.
//!
//! A workspace is a git worktree the app made for one task
//! ([`aai_git::WorktreeManager`]), in the company's own work folder, on a
//! branch of its own. This module lists them and shows what changed in each.
//! It starts nothing: build and run actions are [`crate::repo_actions`],
//! which the owner approved word for word, and an employee's work is started
//! and stopped as everywhere else ([`crate::work`]).
//!
//! What this is not: a sandbox. A workspace separates files, so employees do
//! not overwrite each other's work or the owner's own copy. A program started
//! in it still runs as the Windows user of this computer (see
//! `docs/architecture/SECURITY_MODEL.md`); the page says so.
//!
//! Deleting a workspace's folder is in [`cleanup`].

pub mod cleanup;

use crate::AppCore;
use crate::file_library::{FilePreview, blocking, read_preview};
use aai_core::id::{CompanyId, EmployeeId, RunId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_git::local::{ChangeKind, DiffOptions, DiffTarget, EntryKind};
use aai_git::pr::TracePrState;
use aai_git::worktree::WorktreeStatus;
use aai_git::{
    ConnectedRepo, GitResult, ManagedWorktree, RepositoryId, WorktreeId, WorktreeManager,
};
use aai_projectkit::actions::ActionKind;
use aai_security::Actor;
use aai_tools::Workspace;
use aai_tools::workspace::sensitive_reason;
use aai_workforce::CompanyGit;
use chrono::{DateTime, Utc};
use futures::{StreamExt, stream};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use uuid::Uuid;

pub use aai_git::WorktreeId as DevWorkspaceId;
pub use cleanup::{CleanupPreview, UnsavedItem};

/// Workspaces whose changes are read at the same time (git processes).
const READ_AT_ONCE: usize = 4;
/// The most of one file's differences that is shown.
const MAX_PATCH_BYTES: usize = 256 * 1024;

/// An approved action running in a workspace now.
#[derive(Debug, Clone, Serialize)]
pub struct RunningAction {
    pub run_id: Uuid,
    pub name: String,
    pub kind: ActionKind,
}

#[derive(Debug, Clone, Serialize)]
pub struct WorkspacePullRequest {
    pub number: Option<u64>,
    pub url: Option<String>,
    pub state: TracePrState,
}

#[derive(Debug, Clone, Serialize)]
pub struct DevWorkspace {
    pub id: WorktreeId,
    /// `None`: the repository was removed from the app; the folder is still here.
    pub repository_id: Option<RepositoryId>,
    pub repository: String,
    pub project: Option<String>,
    pub employee_id: Option<EmployeeId>,
    pub employee_name: Option<String>,
    pub task_id: Option<TaskId>,
    pub task_title: Option<String>,
    pub branch: String,
    pub folder: String,
    /// The folder is no longer on disk (deleted outside the app).
    pub missing: bool,
    /// Files that differ from where the task started; `None` when they could
    /// not be read (`problem` says why) or the folder is missing.
    pub changed_files: Option<usize>,
    pub problem: Option<String>,
    /// An employee is working in this workspace right now.
    pub working: bool,
    pub working_run: Option<RunId>,
    pub running: Vec<RunningAction>,
    /// Requests of this task that wait for a decision.
    pub approvals_waiting: usize,
    pub pull_request: Option<WorkspacePullRequest>,
    /// Approved actions of the repository can run here.
    pub can_run_actions: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceChange {
    Added,
    Modified,
    Deleted,
    Renamed,
    Conflict,
}

/// One file that differs from where the task started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WorkspaceFile {
    pub path: String,
    pub old_path: Option<String>,
    pub change: WorkspaceChange,
    /// All of the change is in a commit on the branch.
    pub committed: bool,
    /// Git does not know the file yet (never staged).
    #[serde(skip)]
    untracked: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct DevWorkspaceDetail {
    pub workspace: DevWorkspace,
    pub files: Vec<WorkspaceFile>,
    /// Files git was told not to report changes in; they may differ unseen.
    pub unreported: Vec<String>,
}

/// What changed in one file.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum WorkspaceDiff {
    /// A unified diff, without git's file header. Empty for a bare rename.
    Patch {
        text: String,
        truncated: bool,
    },
    /// A new file git does not know yet: all of it.
    NewFile {
        text: String,
        truncated: bool,
    },
    NotText,
    /// Holds keys or passwords, judging by its name. Never shown.
    Sensitive,
    /// The file no longer differs.
    Unchanged,
    Unreadable {
        reason: String,
    },
}

/// Lookups shared by all rows of one list.
struct Around {
    company: CompanyId,
    manager: WorktreeManager,
    /// Newest first.
    worktrees: Vec<ManagedWorktree>,
    repos: HashMap<RepositoryId, ConnectedRepo>,
    waiting: HashMap<TaskId, usize>,
}

impl AppCore {
    /// The workspaces of a company, newest first.
    pub async fn dev_workspaces(
        &self,
        actor: &Actor,
        company: CompanyId,
    ) -> CoreResult<Vec<DevWorkspace>> {
        self.may_see_files(actor, company).await?;
        let around = self.around_workspaces(company).await?;
        // Made before the stream: a closure over `&w` inside it keeps the
        // Tauri command's future from being `Send`.
        let rows: Vec<_> = around
            .worktrees
            .iter()
            .map(|w| self.dev_workspace_row(&around, w))
            .collect();
        let rows: Vec<_> = stream::iter(rows).buffered(READ_AT_ONCE).collect().await;
        rows.into_iter().map(|r| r.map(|(row, _)| row)).collect()
    }

    /// One workspace with its changed files.
    pub async fn dev_workspace(
        &self,
        actor: &Actor,
        company: CompanyId,
        id: WorktreeId,
    ) -> CoreResult<DevWorkspaceDetail> {
        self.may_see_files(actor, company).await?;
        let around = self.around_workspaces(company).await?;
        let w = find(&around.worktrees, id)?;
        let (mut workspace, files) = self.dev_workspace_row(&around, w).await?;
        let mut unreported = Vec::new();
        if workspace.changed_files.is_some() {
            match around.manager.repo(w).masked().await {
                Ok(m) => unreported = m,
                Err(e) => workspace.problem = Some(e.to_string()),
            }
        }
        Ok(DevWorkspaceDetail {
            workspace,
            files,
            unreported,
        })
    }

    /// What changed in one file of the workspace. Only files on its list of
    /// changes are read.
    pub async fn dev_workspace_diff(
        &self,
        actor: &Actor,
        company: CompanyId,
        id: WorktreeId,
        path: &str,
    ) -> CoreResult<WorkspaceDiff> {
        self.may_see_files(actor, company).await?;
        let (manager, w) = self.workspace_of(company, id).await?;
        own_folder(&manager, &w)?;
        let files = changed_files(&manager, &w).await?;
        let Some(file) = files.into_iter().find(|f| f.path == path) else {
            return Ok(WorkspaceDiff::Unchanged);
        };
        let names: Vec<String> = file.old_path.into_iter().chain([file.path]).collect();
        if names.iter().any(|p| sensitive_reason(p).is_some()) {
            return Ok(WorkspaceDiff::Sensitive);
        }
        if file.untracked {
            let (root, path) = (w.path.clone(), path.to_string());
            return Ok(match blocking(move || read_preview(&root, &path)).await? {
                FilePreview::Text {
                    text, truncated, ..
                } => WorkspaceDiff::NewFile { text, truncated },
                FilePreview::NotText { .. } => WorkspaceDiff::NotText,
                FilePreview::Sensitive => WorkspaceDiff::Sensitive,
                FilePreview::Missing => WorkspaceDiff::Unchanged,
                FilePreview::Unreadable { reason } => WorkspaceDiff::Unreadable { reason },
            });
        }
        // The path is a name, not a pattern: `:(glob)` and `*` mean themselves.
        let git = self
            .git
            .cli()
            .clone()
            .with_env("GIT_LITERAL_PATHSPECS", "1")
            .at(&w.path);
        let from = started_from(&manager, &w).await?;
        let options = DiffOptions {
            max_patch_bytes: MAX_PATCH_BYTES,
            paths: names,
            ..DiffOptions::default()
        };
        let diff = git.diff(&DiffTarget::Against(from), &options).await?;
        if diff.stat.iter().any(|s| s.binary) {
            return Ok(WorkspaceDiff::NotText);
        }
        Ok(WorkspaceDiff::Patch {
            text: hunks(&diff.patch),
            truncated: diff.patch_truncated,
        })
    }

    /// The workspace's folder, checked to be the app's own, to open it.
    pub async fn dev_workspace_folder(
        &self,
        actor: &Actor,
        company: CompanyId,
        id: WorktreeId,
    ) -> CoreResult<PathBuf> {
        self.may_see_files(actor, company).await?;
        let (manager, w) = self.workspace_of(company, id).await?;
        own_folder(&manager, &w)?;
        Ok(Workspace::new(&w.path)?.root().to_path_buf())
    }

    fn workspace_manager(&self, company: CompanyId) -> CoreResult<WorktreeManager> {
        Ok(CompanyGit::new(
            self.db.clone(),
            self.git.clone(),
            self.git.cli().clone(),
            self.workspaces_dir(),
        )
        .worktrees(company)?)
    }

    async fn workspace_of(
        &self,
        company: CompanyId,
        id: WorktreeId,
    ) -> CoreResult<(WorktreeManager, ManagedWorktree)> {
        let manager = self.workspace_manager(company)?;
        let w = find(&manager.list_managed().await?, id)?.clone();
        Ok((manager, w))
    }

    async fn around_workspaces(&self, company: CompanyId) -> CoreResult<Around> {
        let mut waiting: HashMap<TaskId, usize> = HashMap::new();
        for a in self.tools.approvals().list_pending(Some(company)).await? {
            if let Some(t) = a.task_id {
                *waiting.entry(t).or_default() += 1;
            }
        }
        let manager = self.workspace_manager(company)?;
        Ok(Around {
            company,
            worktrees: manager.list_managed().await?,
            manager,
            repos: self
                .git
                .list_repositories()
                .await?
                .into_iter()
                .map(|r| (r.id, r))
                .collect(),
            waiting,
        })
    }

    async fn dev_workspace_row(
        &self,
        around: &Around,
        w: &ManagedWorktree,
    ) -> CoreResult<(DevWorkspace, Vec<WorkspaceFile>)> {
        let company = around.company;
        let repo = w.repository_id.and_then(|id| around.repos.get(&id));
        // A name that cannot be read is left out; the workspace is still listed.
        let task = match w.task_id {
            Some(t) => known("task", self.tasks.get_task(t).await),
            None => None,
        }
        .filter(|t| t.company == company);
        let project = match task
            .as_ref()
            .and_then(|t| t.project)
            .or(repo.and_then(|r| r.project_id))
        {
            Some(p) => known("project", self.tasks.get_project(p).await),
            None => None,
        }
        .filter(|p| p.company == company);
        let employee = match w.employee_id {
            Some(e) => known("employee", self.org.get_employee(e).await),
            None => None,
        }
        .filter(|e| e.company_id == company);

        let missing = is_gone(w);
        let read = match own_folder(&around.manager, w) {
            _ if missing => Ok(None),
            Ok(()) => changed_files(&around.manager, w)
                .await
                .map(Some)
                .map_err(CoreError::from),
            Err(e) => Err(e),
        };
        let (files, problem) = match read {
            Ok(files) => (files, None),
            Err(e) => (None, Some(e.to_string())),
        };

        let working_run = self.workspace_run(w).await?;
        let mut running = Vec::new();
        for id in self.repo_action_runs.in_folder(&w.path) {
            let run = self.repo_action_store().run(id).await;
            running.extend(known("running action", run).map(|r| RunningAction {
                run_id: id,
                name: r.name,
                kind: r.kind,
            }));
        }
        let trace = match w.repository_id {
            Some(r) => self.git.trace().for_branch(r, &w.branch).await?,
            None => None,
        };
        let pull_request = trace.and_then(|t| {
            Some(WorkspacePullRequest {
                state: t.pr_state?,
                number: t.pr_number,
                // It becomes a link in the app: web addresses only.
                url: t.pr_url.filter(|u| u.starts_with("https://")),
            })
        });
        // Actions run in the task's first folder in the repository (see
        // `repo_action_folder`), so only that one offers them.
        let runs_actions = around.worktrees.iter().rev().find(|o| {
            o.status == WorktreeStatus::Active
                && o.task_id == w.task_id
                && o.repository_id == w.repository_id
                && o.path.is_dir()
        });
        let row = DevWorkspace {
            id: w.id,
            repository_id: repo.map(|r| r.id),
            repository: repo.map_or_else(
                || {
                    w.repo_root
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default()
                },
                ConnectedRepo::full_name,
            ),
            project: project.map(|p| p.name),
            employee_id: employee.as_ref().map(|e| e.id),
            employee_name: employee.map(|e| e.name),
            can_run_actions: task.is_some()
                && problem.is_none()
                && repo.is_some_and(|r| r.local_path.as_ref().is_some_and(|p| p.is_dir()))
                && runs_actions.is_some_and(|o| o.id == w.id),
            approvals_waiting: task
                .as_ref()
                .and_then(|t| around.waiting.get(&t.id).copied())
                .unwrap_or(0),
            task_id: task.as_ref().map(|t| t.id),
            task_title: task.map(|t| t.title),
            branch: w.branch.clone(),
            folder: w.path.display().to_string(),
            missing,
            changed_files: files.as_ref().map(Vec::len),
            problem,
            working: working_run.is_some(),
            working_run: working_run.flatten(),
            running,
            pull_request,
            created_at: w.created_at,
        };
        Ok((row, files.unwrap_or_default()))
    }

    /// `Some` while an employee works in this workspace, with the run once it
    /// exists. A task handed to someone else runs in that person's folder.
    async fn workspace_run(&self, w: &ManagedWorktree) -> CoreResult<Option<Option<RunId>>> {
        let Some(task) = w.task_id.filter(|t| self.is_task_running(*t)) else {
            return Ok(None);
        };
        Ok(match self.dispatcher.open_run(task).await? {
            Some(r) if w.employee_id.is_some_and(|e| e != r.employee_id) => None,
            run => Some(run.map(|r| r.id)),
        })
    }
}

/// A record a row only mentions: when it cannot be read, that is logged.
fn known<T, E: std::fmt::Display>(what: &str, read: Result<T, E>) -> Option<T> {
    read.map_err(|e| tracing::warn!(error = %e, "a workspace's {what} could not be read"))
        .ok()
}

fn find(all: &[ManagedWorktree], id: WorktreeId) -> CoreResult<&ManagedWorktree> {
    all.iter()
        .find(|w| w.id == id)
        .ok_or_else(|| CoreError::not_found("workspace", id))
}

/// Nothing at all is at the folder's place.
fn is_gone(w: &ManagedWorktree) -> bool {
    matches!(std::fs::symlink_metadata(&w.path), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
}

/// The folder is where the app made it, and no link leads elsewhere.
fn own_folder(manager: &WorktreeManager, w: &ManagedWorktree) -> CoreResult<()> {
    if is_gone(w) {
        return Err(CoreError::Invalid(
            "the workspace's folder is no longer on this computer".into(),
        ));
    }
    if manager.manages(&w.path) {
        return Ok(());
    }
    Err(CoreError::Invalid(format!(
        "{} was replaced by a link to another place, so the app does not touch it",
        w.path.display()
    )))
}

/// The commit changes are counted from, as [`WorktreeManager::changed_paths`].
async fn started_from(manager: &WorktreeManager, w: &ManagedWorktree) -> GitResult<String> {
    Ok(manager
        .repo(w)
        .merge_base(&w.base_commit, "HEAD")
        .await?
        .unwrap_or_else(|| w.base_commit.clone()))
}

/// Every file that differs from where the task started, committed or not.
async fn changed_files(
    manager: &WorktreeManager,
    w: &ManagedWorktree,
) -> GitResult<Vec<WorkspaceFile>> {
    let repo = manager.repo(w);
    let from = started_from(manager, w).await?;
    let status = repo.status().await?;
    let mut uncommitted: BTreeSet<&str> = BTreeSet::new();
    let mut files: BTreeMap<String, WorkspaceFile> = BTreeMap::new();
    for e in &status.entries {
        if e.kind == EntryKind::Ignored {
            continue;
        }
        uncommitted.insert(&e.path);
        uncommitted.extend(e.orig_path.as_deref());
        if e.kind == EntryKind::Untracked {
            let new = WorkspaceFile {
                path: e.path.clone(),
                old_path: None,
                change: WorkspaceChange::Added,
                committed: false,
                untracked: true,
            };
            files.insert(e.path.clone(), new);
        }
    }
    for f in repo.changed_files_in(&DiffTarget::Against(from)).await? {
        // Deleted for git but back on disk without it: shown as new.
        if files.contains_key(&f.path) {
            continue;
        }
        let committed = !uncommitted.contains(f.path.as_str())
            && f.old_path
                .as_deref()
                .is_none_or(|p| !uncommitted.contains(p));
        let changed = WorkspaceFile {
            path: f.path.clone(),
            old_path: f.old_path,
            change: match f.kind {
                ChangeKind::Added | ChangeKind::Copied => WorkspaceChange::Added,
                ChangeKind::Modified | ChangeKind::TypeChanged => WorkspaceChange::Modified,
                ChangeKind::Deleted => WorkspaceChange::Deleted,
                ChangeKind::Renamed => WorkspaceChange::Renamed,
                ChangeKind::Unmerged => WorkspaceChange::Conflict,
            },
            committed,
            untracked: false,
        };
        files.insert(f.path, changed);
    }
    Ok(files.into_values().collect())
}

/// The patch from its first change on: git's header repeats what the page
/// shows already. A patch without one (a bare rename) is empty.
fn hunks(patch: &str) -> String {
    match patch.find("\n@@ ") {
        Some(i) => patch[i + 1..].to_string(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::hunks;

    #[test]
    fn the_header_is_cut_and_a_bare_rename_is_empty() {
        let p = "diff --git a/x b/x\nindex 1..2 100644\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b\n";
        assert_eq!(hunks(p), "@@ -1 +1 @@\n-a\n+b\n");
        assert_eq!(hunks("diff --git a/x b/y\nrename from x\n"), "");
    }
}
