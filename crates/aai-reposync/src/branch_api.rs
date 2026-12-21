//! Agent branches: where they start, what they are called, which existing
//! branches the owner assigned, who may push where, and stale-branch listing.

use crate::branches::{
    BranchFacts, BranchPermission, BranchVars, StaleBranch, branch_permission, is_git_safe,
    is_protected, render_pattern,
};
use crate::error::{SyncError, SyncResult};
use crate::model::require_person;
use crate::model::{ActorRecord, PUSH_REMOTE};
use crate::probe::remote_head;
use crate::service::RepoSync;
use crate::store::branches::BranchAssignment;
use aai_core::id::{EmployeeId, TaskId};
use aai_git::pr::TracePrState;
use aai_git::{ConnectedRepo, RepositoryId, WorktreeManager};
use aai_security::Actor;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Highest numeric suffix tried when a generated name is taken.
const MAX_NAME_SUFFIX: u32 = 50;

/// Where agent work on a repository starts and goes. The application passes
/// `base_ref` to `WorktreeManager::create` (`NewWorktree::base_ref`) and
/// `pr_base` to `GitService::open_pull_request` (`PullRequestRequest::base`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentWorkBase {
    pub work_branch: String,
    /// `refs/remotes/<remote>/<work branch>`.
    pub base_ref: String,
    /// The branch PRs target (on the upstream in fork mode).
    pub pr_base: String,
    /// Where agent branches are pushed.
    pub push_remote: String,
    pub fork: bool,
    pub allow_new_branches: bool,
}

/// Audit-ready record of an owner assigning (or releasing) a branch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchAssignmentRecord {
    pub repository_id: RepositoryId,
    pub branch: String,
    pub task_id: Option<TaskId>,
    pub employee_id: Option<EmployeeId>,
    pub actor: ActorRecord,
    pub assigned: bool,
    pub at: DateTime<Utc>,
}

impl RepoSync {
    pub async fn agent_work_base(&self, repo_id: RepositoryId) -> SyncResult<AgentWorkBase> {
        let repo = self.git.get_repository(repo_id).await?;
        let s = self.store.settings(repo_id).await?;
        if !s.selected_for_agents {
            return Err(SyncError::NotAuthorised(format!(
                "{} is not selected for agents",
                repo.full_name()
            )));
        }
        let work = s.effective_work_branch(&repo);
        Ok(AgentWorkBase {
            base_ref: s.base_ref(&repo),
            pr_base: work.clone(),
            work_branch: work,
            push_remote: PUSH_REMOTE.to_string(),
            fork: matches!(s.mode, crate::model::RemoteMode::Fork { .. }),
            allow_new_branches: s.allow_new_branches,
        })
    }

    /// A fresh, unused branch name for a task from the owner's pattern.
    /// Never returns a name that exists locally, on the push remote, in the
    /// worktree registry or in the PR records, so no branch carrying someone
    /// else's commits is reused.
    pub async fn new_branch_name(
        &self,
        repo_id: RepositoryId,
        vars: &BranchVars,
    ) -> SyncResult<String> {
        let repo = self.git.get_repository(repo_id).await?;
        let s = self.store.settings(repo_id).await?;
        if !s.selected_for_agents || !s.allow_new_branches {
            return Err(SyncError::NotAuthorised(
                "agents may not create branches on this repository; the owner assigns existing ones".into(),
            ));
        }
        let base = render_pattern(&s.branch_pattern, vars)?;
        let work = s.effective_work_branch(&repo);
        for n in 1..=MAX_NAME_SUFFIX {
            let name = if n == 1 {
                base.clone()
            } else {
                format!("{base}-{n}")
            };
            if name == work || name == repo.default_branch || is_protected(&repo.policy, &name) {
                continue;
            }
            if !self.name_taken(&repo, &name).await? {
                return Ok(name);
            }
        }
        Err(SyncError::Busy(format!("no free branch name for '{base}'")))
    }

    async fn name_taken(&self, repo: &ConnectedRepo, name: &str) -> SyncResult<bool> {
        let clone = self.clone_of(repo).await?;
        if clone.branch_exists(name).await?
            || remote_head(&clone, PUSH_REMOTE, name).await?.is_some()
        {
            return Ok(true);
        }
        if self.git.trace().for_branch(repo.id, name).await?.is_some() {
            return Ok(true);
        }
        let worktrees =
            WorktreeManager::new(self.store.pool.clone(), self.cli.clone(), clone.dir())
                .list(clone.dir())
                .await?;
        Ok(worktrees.iter().any(|w| w.branch == name))
    }

    /// The owner assigns an existing branch to a task (the way agents work
    /// when "Agents may create new branches" is off).
    pub async fn assign_branch(
        &self,
        repo_id: RepositoryId,
        branch: &str,
        task: TaskId,
        employee: EmployeeId,
        actor: &Actor,
    ) -> SyncResult<BranchAssignmentRecord> {
        let actor = require_person(actor)?;
        let repo = self.git.get_repository(repo_id).await?;
        let s = self.store.settings(repo_id).await?;
        if !is_git_safe(branch) {
            return Err(SyncError::invalid(format!(
                "'{branch}' is not a valid branch name"
            )));
        }
        if branch == s.effective_work_branch(&repo) || branch == repo.default_branch {
            return Err(SyncError::invalid(
                "agents never work directly on the work or default branch",
            ));
        }
        if is_protected(&repo.policy, branch) {
            return Err(SyncError::invalid(format!(
                "'{branch}' is protected by the repository policy"
            )));
        }
        self.fetch_remotes(&repo, &s).await?;
        if !self.on_remote(&repo, PUSH_REMOTE, branch).await? {
            return Err(SyncError::invalid(format!(
                "'{branch}' does not exist on '{PUSH_REMOTE}'"
            )));
        }
        let at = aai_core::now();
        let a = BranchAssignment {
            branch: branch.to_string(),
            task_id: task,
            employee_id: employee,
        };
        self.store.assign_branch(repo_id, &a, &actor, at).await?;
        Ok(BranchAssignmentRecord {
            repository_id: repo_id,
            branch: branch.to_string(),
            task_id: Some(task),
            employee_id: Some(employee),
            actor,
            assigned: true,
            at,
        })
    }

    pub async fn release_branch(
        &self,
        repo_id: RepositoryId,
        branch: &str,
        actor: &Actor,
    ) -> SyncResult<BranchAssignmentRecord> {
        let actor = require_person(actor)?;
        let held = self.store.assignment(repo_id, branch).await?;
        self.store.release_branch(repo_id, branch).await?;
        Ok(BranchAssignmentRecord {
            repository_id: repo_id,
            branch: branch.to_string(),
            task_id: held.as_ref().map(|a| a.task_id),
            employee_id: held.map(|a| a.employee_id),
            actor,
            assigned: false,
            at: aai_core::now(),
        })
    }

    /// May `employee`, working on `task`, push to `branch`? The application
    /// asks this before every agent push.
    pub async fn branch_permission(
        &self,
        repo_id: RepositoryId,
        branch: &str,
        employee: EmployeeId,
        task: Option<TaskId>,
    ) -> SyncResult<BranchPermission> {
        let repo = self.git.get_repository(repo_id).await?;
        let s = self.store.settings(repo_id).await?;
        if !s.selected_for_agents {
            return Ok(BranchPermission::Refused {
                reason: "the repository is not selected for agents".into(),
            });
        }
        let assignment = self.store.assignment(repo_id, branch).await?;
        let created = match &repo.local_path {
            Some(dir) => WorktreeManager::new(self.store.pool.clone(), self.cli.clone(), dir)
                .list(dir)
                .await?
                .iter()
                .any(|w| w.branch == branch && w.employee_id == Some(employee)),
            None => false,
        };
        let facts = BranchFacts {
            is_work_branch: branch == s.effective_work_branch(&repo),
            is_default_branch: branch == repo.default_branch,
            is_protected: is_protected(&repo.policy, branch),
            assigned_to_task: assignment
                .as_ref()
                .is_some_and(|a| Some(a.task_id) == task && a.employee_id == employee),
            assigned_elsewhere: assignment
                .filter(|a| Some(a.task_id) != task || a.employee_id != employee)
                .map(|a| a.task_id),
            created_by_employee: created,
        };
        Ok(branch_permission(&facts, s.allow_new_branches, employee))
    }

    /// Agent branches whose PR was merged or closed and which still exist.
    /// Listed only: deleting needs the owner's approval and never happens here.
    pub async fn stale_branches(&self, repo_id: RepositoryId) -> SyncResult<Vec<StaleBranch>> {
        let repo = self.git.get_repository(repo_id).await?;
        self.stale_branches_of(&repo).await
    }

    pub(crate) async fn stale_count(&self, repo: &ConnectedRepo) -> SyncResult<u32> {
        let n = self.stale_branches_of(repo).await?.len();
        Ok(u32::try_from(n).unwrap_or(u32::MAX))
    }

    pub(crate) async fn stale_branches_of(
        &self,
        repo: &ConnectedRepo,
    ) -> SyncResult<Vec<StaleBranch>> {
        let Some(dir) = &repo.local_path else {
            return Ok(Vec::new());
        };
        // Deleted or moved since: no branches here, and no reason to fail
        // the list of all repositories.
        if !dir.is_dir() {
            return Ok(Vec::new());
        }
        let clone = self.cli.open(dir).await?;
        let active = WorktreeManager::new(self.store.pool.clone(), self.cli.clone(), dir)
            .list(dir)
            .await?;
        let mut out = Vec::new();
        for t in self
            .git
            .trace()
            .for_repository(repo.id, self.config.trace_limit)
            .await?
        {
            let state = match t.pr_state {
                Some(TracePrState::Merged) => "merged",
                Some(TracePrState::Closed) => "closed",
                _ => continue,
            };
            if t.employee_id.is_none() || !is_git_safe(&t.branch) {
                continue;
            }
            let on_remote = remote_head(&clone, PUSH_REMOTE, &t.branch).await?.is_some();
            let local = clone.branch_exists(&t.branch).await?;
            if !on_remote && !local {
                continue;
            }
            out.push(StaleBranch {
                has_active_worktree: active.iter().any(|w| w.branch == t.branch),
                branch: t.branch,
                pr_number: t.pr_number,
                pr_state: state.to_string(),
                employee_id: t.employee_id,
                on_remote,
                local,
            });
        }
        Ok(out)
    }
}
