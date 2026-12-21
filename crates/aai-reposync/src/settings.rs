//! Owner settings: selection, "Keep up to date", work branch, fork/direct,
//! interval, strategy and branch creation. Every change needs a person and
//! returns an audit-ready record.

use crate::branches::{is_git_safe, validate_pattern};
use crate::error::{SyncError, SyncResult};
use crate::model::require_person;
use crate::model::{
    MAX_INTERVAL_SECS, MIN_INTERVAL_SECS, OpenAgentBranch, RemoteMode, RepoSyncSettings,
    RetargetConfirmation, SettingsChange, SettingsPatch, WorkBranchPreview,
};
use crate::plan::{base_of, targets};
use crate::probe::remote_head;
use crate::service::RepoSync;
use aai_git::{ConnectedRepo, RepositoryId, WorktreeManager};
use aai_security::Actor;

/// Most branch names returned for the work-branch dropdown.
const MAX_LISTED_BRANCHES: usize = 2000;

fn valid_remote_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with(['-', '.'])
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

/// The owner's settings on their own, for what is built before [`RepoSync`].
#[derive(Clone)]
pub struct SettingsReader {
    store: crate::store::Store,
}

impl SettingsReader {
    pub fn new(db: &aai_storage::Db) -> Self {
        Self {
            store: crate::store::Store::new(db.pool().clone()),
        }
    }

    pub async fn get(&self, repo: RepositoryId) -> SyncResult<RepoSyncSettings> {
        self.store.settings(repo).await
    }
}

#[async_trait::async_trait]
impl aai_git::service::WorkBranches for SettingsReader {
    async fn work_branch(&self, repo: &ConnectedRepo) -> aai_git::GitResult<String> {
        let settings = self.get(repo.id).await.map_err(git_error)?;
        Ok(settings.effective_work_branch(repo))
    }

    async fn open_to_employees(&self, repo: &ConnectedRepo) -> aai_git::GitResult<bool> {
        Ok(self
            .get(repo.id)
            .await
            .map_err(git_error)?
            .selected_for_agents)
    }
}

fn git_error(e: SyncError) -> aai_git::GitError {
    match e {
        SyncError::Git(e) => e,
        e => aai_git::GitError::invalid(e.to_string()),
    }
}

impl RepoSync {
    /// Every agent branch/PR of the repository, on any base. The screen
    /// marks those whose `base_branch` is not the current work branch.
    pub async fn agent_branches(&self, repo_id: RepositoryId) -> SyncResult<Vec<OpenAgentBranch>> {
        let repo = self.git.get_repository(repo_id).await?;
        let settings = self.store.settings(repo_id).await?;
        self.all_agent_branches(&repo, &settings).await
    }

    pub(crate) async fn all_agent_branches(
        &self,
        repo: &ConnectedRepo,
        settings: &RepoSyncSettings,
    ) -> SyncResult<Vec<OpenAgentBranch>> {
        let Some(dir) = &repo.local_path else {
            return Ok(Vec::new());
        };
        let worktrees = WorktreeManager::new(self.store.pool.clone(), self.cli.clone(), dir)
            .list(dir)
            .await?;
        let traces = self
            .git
            .trace()
            .for_repository(repo.id, self.config.trace_limit)
            .await?;
        let current = settings.effective_work_branch(repo);
        let retargets = self.store.retargets(repo.id).await?;
        Ok(targets(worktrees, traces)
            .into_iter()
            .filter_map(|(branch, t)| {
                let employee = t
                    .worktree
                    .as_ref()
                    .and_then(|w| w.employee_id)
                    .or(t.trace.as_ref().and_then(|r| r.employee_id))?;
                let base = match retargets.get(&branch) {
                    Some(r) if r.done => r.to.clone(),
                    _ => base_of(&t, &current, settings.mode.base_remote()),
                };
                Some(OpenAgentBranch {
                    pr_number: t.trace.as_ref().and_then(|r| r.pr_number),
                    employee_id: Some(employee),
                    base_branch: base,
                    branch,
                })
            })
            .collect())
    }

    /// Agent branches based on `base`.
    pub(crate) async fn agent_branches_on(
        &self,
        repo: &ConnectedRepo,
        settings: &RepoSyncSettings,
        base: &str,
    ) -> SyncResult<Vec<OpenAgentBranch>> {
        let mut all = self.all_agent_branches(repo, settings).await?;
        all.retain(|b| b.base_branch == base);
        Ok(all)
    }

    /// Remote branches for the work-branch dropdown (fetches first).
    pub async fn remote_branches(&self, repo_id: RepositoryId) -> SyncResult<Vec<String>> {
        let repo = self.git.get_repository(repo_id).await?;
        let settings = self.store.settings(repo_id).await?;
        self.fetch_remotes(&repo, &settings).await?;
        let mut names = self
            .git
            .remote_branches(&repo, settings.mode.base_remote())
            .await?;
        names.truncate(MAX_LISTED_BRANCHES);
        Ok(names)
    }

    /// What switching the work branch to `to` would do. Nothing changes.
    pub async fn preview_work_branch(
        &self,
        repo_id: RepositoryId,
        to: &str,
    ) -> SyncResult<WorkBranchPreview> {
        let repo = self.git.get_repository(repo_id).await?;
        let settings = self.store.settings(repo_id).await?;
        let from = settings.effective_work_branch(&repo);
        let mut next = settings.clone();
        next.work_branch = Some(to.to_string());
        self.fetch_remotes(&repo, &next).await?;
        let exists = is_git_safe(to) && self.on_remote(&repo, next.mode.base_remote(), to).await?;
        Ok(WorkBranchPreview {
            repository_id: repo_id,
            open_on_previous: self.agent_branches_on(&repo, &settings, &from).await?,
            from,
            to: to.to_string(),
            exists_on_remote: exists,
        })
    }

    /// Apply a settings change made by a person.
    pub async fn set_settings(
        &self,
        repo_id: RepositoryId,
        patch: SettingsPatch,
        actor: &Actor,
    ) -> SyncResult<SettingsChange> {
        let actor = require_person(actor)?;
        let repo = self.git.get_repository(repo_id).await?;
        let before = self.store.settings(repo_id).await?;
        let mut after = before.clone();
        if let Some(v) = patch.selected_for_agents {
            after.selected_for_agents = v;
        }
        if let Some(v) = patch.keep_up_to_date {
            after.keep_up_to_date = v;
        }
        if let Some(v) = patch.work_branch {
            after.work_branch = v.map(|b| b.trim().to_string()).filter(|b| !b.is_empty());
        }
        if let Some(v) = patch.mode {
            after.mode = v;
        }
        if let Some(v) = patch.interval_seconds {
            after.interval_seconds = v;
        }
        if let Some(v) = patch.strategy {
            after.strategy = v;
        }
        if let Some(v) = patch.allow_new_branches {
            after.allow_new_branches = v;
        }
        if let Some(v) = patch.branch_pattern {
            after.branch_pattern = v.trim().to_string();
        }
        if !after.selected_for_agents {
            after.keep_up_to_date = false;
        }
        self.validate(&repo, &before, &after).await?;
        let at = aai_core::now();
        let from = before.effective_work_branch(&repo);
        let left = if after.effective_work_branch(&repo) != from {
            self.agent_branches_on(&repo, &before, &from).await?
        } else {
            Vec::new()
        };
        after.updated_by = Some(actor.clone());
        after.updated_at = Some(at);
        let resumed = self.store.save_settings(&after, &actor, at).await?;
        Ok(SettingsChange {
            repository_id: repo_id,
            repository: repo.full_name(),
            actor,
            before,
            after,
            left_on_previous_branch: left,
            resumed_polling: resumed,
            at,
        })
    }

    async fn validate(
        &self,
        repo: &ConnectedRepo,
        before: &RepoSyncSettings,
        after: &RepoSyncSettings,
    ) -> SyncResult<()> {
        if !(MIN_INTERVAL_SECS..=MAX_INTERVAL_SECS).contains(&after.interval_seconds) {
            return Err(SyncError::invalid(format!(
                "the check interval must be between {MIN_INTERVAL_SECS} and {MAX_INTERVAL_SECS} seconds"
            )));
        }
        validate_pattern(&after.branch_pattern)?;
        if after.keep_up_to_date && repo.local_path.is_none() {
            return Err(SyncError::invalid(
                "keeping a repository up to date needs a local clone",
            ));
        }
        let work = after.effective_work_branch(repo);
        if !is_git_safe(&work) || work.contains(['*', '?', '[']) {
            return Err(SyncError::invalid(format!(
                "'{work}' is not a branch name (patterns like dev/** select CI branches, not a work branch)"
            )));
        }
        if let RemoteMode::Fork {
            upstream_remote,
            upstream_url,
        } = &after.mode
        {
            if !valid_remote_name(upstream_remote) || upstream_remote == crate::model::PUSH_REMOTE {
                return Err(SyncError::invalid(format!(
                    "'{upstream_remote}' cannot name the upstream remote"
                )));
            }
            let clone = self.clone_of(repo).await?;
            if clone.remote_url(upstream_remote).await?.is_none() {
                let url = upstream_url.as_deref().ok_or_else(|| {
                    SyncError::invalid(format!(
                        "the clone has no '{upstream_remote}' remote; give the upstream URL"
                    ))
                })?;
                clone.add_remote(upstream_remote, url).await?;
            }
        }
        let remote_changed =
            work != before.effective_work_branch(repo) || after.mode != before.mode;
        if remote_changed && repo.local_path.is_some() {
            self.fetch_remotes(repo, after).await?;
            if !self
                .on_remote(repo, after.mode.base_remote(), &work)
                .await?
            {
                return Err(SyncError::invalid(format!(
                    "work branch '{work}' does not exist on '{}'",
                    after.mode.base_remote()
                )));
            }
        }
        Ok(())
    }

    /// The owner confirms moving these agent branches/PRs (left on an older
    /// work branch) to the current work branch. Nothing else is ever retargeted.
    pub async fn confirm_retarget(
        &self,
        repo_id: RepositoryId,
        branches: &[String],
        actor: &Actor,
    ) -> SyncResult<RetargetConfirmation> {
        let actor = require_person(actor)?;
        let repo = self.git.get_repository(repo_id).await?;
        let settings = self.store.settings(repo_id).await?;
        let to = settings.effective_work_branch(&repo);
        let Some(dir) = &repo.local_path else {
            return Err(SyncError::invalid("the repository has no local clone"));
        };
        let worktrees = WorktreeManager::new(self.store.pool.clone(), self.cli.clone(), dir)
            .list(dir)
            .await?;
        let traces = self
            .git
            .trace()
            .for_repository(repo.id, self.config.trace_limit)
            .await?;
        let all = targets(worktrees, traces);
        let mut chosen = Vec::new();
        for b in branches {
            let t = all
                .get(b)
                .ok_or_else(|| SyncError::not_found("agent branch", b))?;
            let base = base_of(t, &to, settings.mode.base_remote());
            if base == to {
                continue;
            }
            chosen.push(OpenAgentBranch {
                branch: b.clone(),
                pr_number: t.trace.as_ref().and_then(|r| r.pr_number),
                employee_id: t.worktree.as_ref().and_then(|w| w.employee_id),
                base_branch: base,
            });
        }
        let at = aai_core::now();
        self.store
            .confirm_retargets(repo_id, &chosen, &to, &actor, at)
            .await?;
        Ok(RetargetConfirmation {
            repository_id: repo_id,
            actor,
            to,
            branches: chosen,
            at,
        })
    }

    /// Is `branch` on `remote` (as of the last fetch)?
    pub(crate) async fn on_remote(
        &self,
        repo: &ConnectedRepo,
        remote: &str,
        branch: &str,
    ) -> SyncResult<bool> {
        Ok(remote_head(&self.clone_of(repo).await?, remote, branch)
            .await?
            .is_some())
    }
}
