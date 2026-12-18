//! Classifying agent branches for a new base SHA. Reads only: no worktree,
//! branch or remote is changed here, so the same code serves the preview.

use crate::branches::is_protected;
use crate::error::SyncResult;
use crate::guard::{PushRequest, SyncGuard};
use crate::model::{PUSH_REMOTE, RepoSyncSettings, UpdateStrategy};
use crate::outcome::{BranchClass, BranchPlan, PushPlan};
use crate::probe::remote_head;
use crate::store::Store;
use crate::store::branches::Retarget;
use aai_git::policy::check_push;
use aai_git::pr::{TracePrState, TraceRecord};
use aai_git::{ConnectedRepo, GitCli, ManagedWorktree};
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub(crate) struct PlanCtx<'a> {
    pub repo: &'a ConnectedRepo,
    pub settings: &'a RepoSyncSettings,
    pub work: String,
    pub base_sha: String,
    pub cli: &'a GitCli,
    pub store: &'a Store,
    pub guard: &'a dyn SyncGuard,
    pub retargets: HashMap<String, Retarget>,
}

/// An agent branch: a managed worktree, a traced PR, or both.
#[derive(Default)]
pub(crate) struct Target {
    pub worktree: Option<ManagedWorktree>,
    pub trace: Option<TraceRecord>,
}

/// Active worktrees of the clone plus branches with an open (or prepared) PR.
pub(crate) fn targets(
    worktrees: Vec<ManagedWorktree>,
    traces: Vec<TraceRecord>,
) -> BTreeMap<String, Target> {
    let mut out: BTreeMap<String, Target> = BTreeMap::new();
    for w in worktrees {
        if w.status == aai_git::worktree::WorktreeStatus::Active {
            let branch = w.branch.clone();
            out.entry(branch).or_default().worktree = Some(w);
        }
    }
    for t in traces {
        let open = matches!(
            t.pr_state,
            Some(TracePrState::Open | TracePrState::DraftPrepared)
        );
        if open || out.contains_key(&t.branch) {
            let branch = t.branch.clone();
            out.entry(branch).or_default().trace = Some(t);
        }
    }
    out
}

/// `origin/dev`, `refs/remotes/upstream/dev`, `refs/heads/dev` -> `dev`. A
/// bare commit id says nothing about the branch: `None`.
pub(crate) fn normalise_base(raw: &str, base_remote: &str) -> Option<String> {
    let mut s = raw.trim();
    for prefix in ["refs/heads/", "refs/remotes/"] {
        s = s.strip_prefix(prefix).unwrap_or(s);
    }
    for remote in [base_remote, PUSH_REMOTE] {
        if let Some(rest) = s.strip_prefix(remote).and_then(|r| r.strip_prefix('/')) {
            s = rest;
        }
    }
    let is_sha = s.len() >= 7 && s.chars().all(|c| c.is_ascii_hexdigit());
    (!s.is_empty() && !is_sha).then(|| s.to_string())
}

/// The branch a target is based on / its PR targets.
pub(crate) fn base_of(t: &Target, work: &str, base_remote: &str) -> String {
    t.trace
        .as_ref()
        .and_then(|r| r.base_branch.as_deref())
        .or(t.worktree.as_ref().map(|w| w.base_ref.as_str()))
        .and_then(|b| normalise_base(b, base_remote))
        .unwrap_or_else(|| work.to_string())
}

fn plan(branch: &str, t: &Target, class: BranchClass) -> BranchPlan {
    BranchPlan {
        branch: branch.to_string(),
        worktree_id: t.worktree.as_ref().map(|w| w.id),
        worktree_path: t.worktree.as_ref().map(|w| w.path.clone()),
        employee_id: t
            .worktree
            .as_ref()
            .and_then(|w| w.employee_id)
            .or(t.trace.as_ref().and_then(|r| r.employee_id)),
        task_id: t
            .worktree
            .as_ref()
            .and_then(|w| w.task_id)
            .or(t.trace.as_ref().and_then(|r| r.task_id)),
        pr_number: t.trace.as_ref().and_then(|r| r.pr_number),
        head: None,
        remote_head: None,
        class,
        push: PushPlan::None,
    }
}

impl PlanCtx<'_> {
    pub(crate) async fn classify(&self, branch: &str, t: &Target) -> SyncResult<BranchPlan> {
        let mut p = plan(branch, t, BranchClass::UpToDate);
        let not_ours = |reason: &str| BranchClass::NotAgentOwned {
            reason: reason.into(),
        };
        let Some(employee) = p.employee_id else {
            p.class = not_ours("no owning employee (the owner's branch)");
            return Ok(p);
        };
        if branch == self.work || branch == self.repo.default_branch {
            p.class = not_ours("the work or default branch is never rewritten");
            return Ok(p);
        }
        if is_protected(&self.repo.policy, branch) {
            p.class = not_ours("protected by the repository policy");
            return Ok(p);
        }
        let base = base_of(t, &self.work, self.settings.mode.base_remote());
        match self.retargets.get(branch) {
            Some(r) if !r.done && r.to == self.work => {
                p.class = BranchClass::PendingRetarget {
                    from: r.from.clone(),
                    to: r.to.clone(),
                };
                return Ok(p);
            }
            Some(r) if r.done && r.to == self.work => {}
            _ if base != self.work => {
                p.class = BranchClass::OtherBase { base };
                return Ok(p);
            }
            _ => {}
        }
        let Some(w) = &t.worktree else {
            p.class = BranchClass::NeedsOwner {
                reason: "open pull request without an active worktree".into(),
            };
            return Ok(p);
        };
        if let Some(reason) = self.guard.employee_paused(employee).await? {
            p.class = BranchClass::Busy { reason };
            return Ok(p);
        }
        if let Some(reason) = self.guard.worktree_busy(w).await? {
            p.class = BranchClass::Busy { reason };
            return Ok(p);
        }
        let git = match self.cli.open(&w.path).await {
            Ok(g) => g,
            Err(e) => {
                p.class = BranchClass::NeedsOwner {
                    reason: format!("worktree unavailable: {e}"),
                };
                return Ok(p);
            }
        };
        if !git.status().await?.is_clean() {
            p.class = BranchClass::Busy {
                reason: "the worktree has uncommitted changes".into(),
            };
            return Ok(p);
        }
        if git.current_branch().await?.as_deref() != Some(branch) {
            p.class = BranchClass::Busy {
                reason: "the worktree is not on its branch".into(),
            };
            return Ok(p);
        }
        let head = git.head_commit().await?;
        p.head = Some(head.clone());
        p.class = self.update_class(&git, &head).await?;
        if matches!(
            p.class,
            BranchClass::UpToDate | BranchClass::NeedsOwner { .. }
        ) {
            return Ok(p);
        }
        self.push_class(&git, &mut p, &head, employee).await?;
        Ok(p)
    }

    async fn update_class(&self, git: &aai_git::Repo, head: &str) -> SyncResult<BranchClass> {
        let Some(mb) = git.merge_base(head, &self.base_sha).await? else {
            return Ok(BranchClass::NeedsOwner {
                reason: "the branch shares no history with the work branch".into(),
            });
        };
        if mb == self.base_sha {
            return Ok(BranchClass::UpToDate);
        }
        if mb == head {
            return Ok(BranchClass::FastForward);
        }
        let ours: BTreeSet<String> = git
            .changed_files(&self.base_sha, head)
            .await?
            .into_iter()
            .map(|f| f.path)
            .collect();
        let files: Vec<String> = git
            .changed_files(head, &self.base_sha)
            .await?
            .into_iter()
            .map(|f| f.path)
            .filter(|f| ours.contains(f))
            .collect();
        Ok(if files.is_empty() {
            BranchClass::CleanRebase
        } else {
            BranchClass::Conflicts { files }
        })
    }

    /// Lease, policy and approval for publishing the update.
    async fn push_class(
        &self,
        git: &aai_git::Repo,
        p: &mut BranchPlan,
        head: &str,
        employee: aai_core::id::EmployeeId,
    ) -> SyncResult<()> {
        let Some(remote) = remote_head(git, PUSH_REMOTE, &p.branch).await? else {
            return Ok(());
        };
        p.remote_head = Some(remote.clone());
        let lease = self.store.lease(self.repo.id, &p.branch).await?;
        let ours = remote == head
            || lease.as_deref() == Some(remote.as_str())
            || git.merge_base(&remote, head).await?.as_deref() == Some(remote.as_str());
        if !ours {
            p.class = BranchClass::LeaseMismatch {
                expected: lease.unwrap_or_else(|| head.to_string()),
                found: remote,
            };
            return Ok(());
        }
        let force = self.settings.strategy == UpdateStrategy::Rebase
            && !matches!(p.class, BranchClass::FastForward);
        p.push = if force {
            PushPlan::ForceWithLease { expected: remote }
        } else {
            PushPlan::Plain
        };
        let gate = check_push(&self.repo.policy, &p.branch, force);
        if !gate.allowed {
            p.class = BranchClass::PushBlocked {
                reason: format!(
                    "{}{}",
                    gate.summary(),
                    if force {
                        " (choose the merge strategy, or allow force-with-lease in the repository policy)"
                    } else {
                        ""
                    }
                ),
            };
            return Ok(());
        }
        let request = PushRequest {
            repository_id: self.repo.id,
            repository: self.repo.full_name(),
            branch: p.branch.clone(),
            employee_id: Some(employee),
            pr_number: p.pr_number,
            force_with_lease: force,
            base_branch: self.work.clone(),
            base_sha: self.base_sha.clone(),
        };
        if self.guard.push_needs_approval(&request).await? {
            p.class = BranchClass::NeedsApproval;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::normalise_base;

    #[test]
    fn bases_are_normalised() {
        assert_eq!(
            normalise_base("origin/dev", "upstream").as_deref(),
            Some("dev")
        );
        assert_eq!(
            normalise_base("refs/remotes/upstream/dev/next", "upstream").as_deref(),
            Some("dev/next")
        );
        assert_eq!(
            normalise_base("refs/heads/main", "origin").as_deref(),
            Some("main")
        );
        assert_eq!(
            normalise_base("0123456789abcdef0123456789abcdef01234567", "origin"),
            None
        );
    }
}
