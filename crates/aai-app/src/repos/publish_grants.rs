//! The owner's choice "open a pull request by itself", for employees on the
//! app's own engine: their `git.push` and `git.open_pull_request` calls run
//! without asking when they push exactly the task's own branch and propose
//! it into the work branch of a repository the owner chose it for. Work that
//! an automation started is not covered.
//!
//! It sits in the gatekeeper beside the grant policy. The gatekeeper still
//! vets the call first, writes its audit row with the grant id, and the
//! hard-refused list wins. Anything else goes to the policies as usual.

use super::finish::FinishPermission;
use aai_core::RiskLevel;
use aai_core::id::CompanyId;
use aai_git::worktree::WorktreeStatus;
use aai_git::{ConnectedRepo, GitService, ManagedWorktree, RepositoryId, WorktreeManager};
use aai_runtime::{RunStore, RuntimeError};
use aai_tools::{Attendance, GrantAnswer, GrantCall, GrantCheck, GrantRefusal, ToolResult};
use async_trait::async_trait;
use std::sync::Arc;

/// Grant ids this layer hands out start with this; the rest is the repository.
const GRANT_PREFIX: &str = "open-pull-requests:";
const PUSH: &str = "git.push";
const OPEN: &str = "git.open_pull_request";

pub(crate) struct PublishGrants {
    pub inner: Arc<dyn GrantCheck>,
    pub permission: FinishPermission,
    pub git: GitService,
    pub runs: RunStore,
    /// Only read from here.
    pub worktrees: WorktreeManager,
}

/// `repository` as the git tools read it.
fn named(repo: &ConnectedRepo, name: &str) -> bool {
    repo.full_name().eq_ignore_ascii_case(name)
        || repo.name.eq_ignore_ascii_case(name)
        || repo.id.to_string() == name
}

impl PublishGrants {
    /// The repository whose standing permission covers `call`, if any.
    async fn covered_by(
        &self,
        call: &GrantCall,
        company: CompanyId,
    ) -> Result<Option<RepositoryId>, String> {
        let text = |e: &dyn std::fmt::Display| e.to_string();
        let run = match self.runs.get(call.run).await {
            Ok(run) => run,
            // Somebody asks about work that has not started.
            Err(RuntimeError::RunNotFound(_)) => return Ok(None),
            Err(e) => return Err(text(&e)),
        };
        let Some(task) = run.task_id else {
            return Ok(None);
        };
        let wanted = call.arguments.get("repository").and_then(|v| v.as_str());
        let mut own: Vec<(ManagedWorktree, ConnectedRepo)> = Vec::new();
        for w in self.worktrees.for_task(task).await.map_err(|e| text(&e))? {
            let Some(id) = w.repository_id else { continue };
            if w.status != WorktreeStatus::Active || w.employee_id != Some(call.employee) {
                continue;
            }
            let repo = self.git.get_repository(id).await.map_err(|e| text(&e))?;
            if wanted.is_none_or(|name| named(&repo, name)) {
                own.push((w, repo));
            }
        }
        // More than one could be meant: a person decides.
        let [(worktree, repo)] = own.as_slice() else {
            return Ok(None);
        };
        let settings = self.permission.for_engine(repo, company).await;
        let Some(settings) = settings.map_err(|e| text(&e))? else {
            return Ok(None);
        };
        let work = settings.effective_work_branch(repo);
        let branch = worktree.branch.as_str();
        if branch == work || branch == repo.default_branch || repo.policy.is_protected(branch) {
            return Ok(None);
        }
        if call
            .arguments
            .get("base")
            .is_some_and(|b| b.as_str() != Some(work.as_str()))
        {
            return Ok(None);
        }
        // The employee can change its folder's git settings: it must still be
        // on the task's own branch and push to the repository's own address.
        let folder = self.worktrees.repo(worktree);
        if folder
            .current_branch()
            .await
            .map_err(|e| text(&e))?
            .as_deref()
            != Some(branch)
        {
            return Ok(None);
        }
        let Some((address, _)) = self.git.host_address(repo).await.map_err(|e| text(&e))? else {
            return Ok(None);
        };
        if folder
            .push_urls("origin")
            .await
            .map_err(|e| text(&e))?
            .as_slice()
            != [address]
        {
            return Ok(None);
        }
        Ok(Some(repo.id))
    }

    /// The answer where this layer has one; `None` leaves it to the grant
    /// and approval policies.
    async fn covered(&self, call: &GrantCall) -> Option<GrantAnswer> {
        let company = call.company?;
        if (call.tool != PUSH && call.tool != OPEN) || call.risk == RiskLevel::Critical {
            return None;
        }
        // Work an automation started may repeat what it just read, and nobody
        // watches it: this permission is not for it (S227).
        if call.attendance != Attendance::Attended {
            return None;
        }
        if let Some(reason) = self.inner.hard_refusal(call) {
            return Some(GrantAnswer::Refused {
                kind: GrantRefusal::HardRefused,
                reason,
            });
        }
        match self.covered_by(call, company).await {
            Ok(repository) => repository.map(|id| GrantAnswer::Allowed {
                grant_id: format!("{GRANT_PREFIX}{id}"),
            }),
            Err(e) => {
                tracing::error!(error = %e, "the permission to open pull requests could not be checked");
                None
            }
        }
    }
}

#[async_trait]
impl GrantCheck for PublishGrants {
    async fn check(&self, call: &GrantCall) -> Result<GrantAnswer, String> {
        match self.covered(call).await {
            Some(answer) => Ok(answer),
            None => self.inner.check(call).await,
        }
    }

    /// As [`Self::check`]: covering a call uses nothing up. A call that belongs
    /// to no run yet is covered by nothing here.
    async fn look(&self, call: &GrantCall) -> Result<GrantAnswer, String> {
        match self.covered(call).await {
            Some(answer) => Ok(answer),
            None => self.inner.look(call).await,
        }
    }

    fn hard_refusal(&self, call: &GrantCall) -> Option<String> {
        self.inner.hard_refusal(call)
    }

    async fn run_ended(&self, run: aai_core::id::RunId) {
        self.inner.run_ended(run).await;
    }

    async fn call_finished(&self, grant_id: &str, result: &ToolResult) {
        if !grant_id.starts_with(GRANT_PREFIX) {
            self.inner.call_finished(grant_id, result).await;
        }
    }
}
