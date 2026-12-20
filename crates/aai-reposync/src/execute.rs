//! Carrying out a [`crate::SyncPlan`], one branch at a time.

use crate::ask::ask_employee;
use crate::error::{SyncResult, clip};
use crate::guard::{
    PushRequest, RebaseTaskRequest, RebaseTasks, RetargetRequest, RetargetResult, SyncGuard,
};
use crate::model::{RepoSyncSettings, UpdateStrategy};
use crate::outcome::{
    BranchClass, BranchOutcome, BranchPlan, Outcome, PushPlan, TaskReason, UpdateKind,
};
use crate::store::Store;
use aai_git::local::{MergeOptions, MergeOutcome, RebaseOutcome};
use aai_git::{ConnectedRepo, GitCli, GitError, GitService, Identity};
use chrono::{DateTime, Utc};

pub(crate) struct ExecCtx<'a> {
    pub repo: &'a ConnectedRepo,
    pub settings: &'a RepoSyncSettings,
    pub work: &'a str,
    pub base_sha: &'a str,
    pub git: &'a GitService,
    pub cli: &'a GitCli,
    pub store: &'a Store,
    pub guard: &'a dyn SyncGuard,
    pub tasks: &'a dyn RebaseTasks,
    pub identity: &'a Identity,
    pub now: DateTime<Utc>,
}

fn failed(e: impl std::fmt::Display) -> Outcome {
    Outcome::Failed {
        error: clip(&e.to_string(), 1000),
    }
}

impl ExecCtx<'_> {
    pub(crate) async fn run(&self, p: &BranchPlan) -> BranchOutcome {
        let outcome = if self.guard.emergency_stopped() {
            Outcome::Deferred {
                reason: "the emergency stop is engaged".into(),
            }
        } else {
            self.branch(p).await.unwrap_or_else(failed)
        };
        BranchOutcome {
            branch: p.branch.clone(),
            pr_number: p.pr_number,
            employee_id: p.employee_id,
            worktree_id: p.worktree_id,
            outcome,
        }
    }

    async fn branch(&self, p: &BranchPlan) -> SyncResult<Outcome> {
        Ok(match &p.class {
            BranchClass::UpToDate => Outcome::UpToDate,
            BranchClass::NotAgentOwned { reason } => Outcome::NotAgentOwned {
                reason: reason.clone(),
            },
            BranchClass::OtherBase { base } => Outcome::Blocked {
                reason: format!(
                    "based on '{base}', not the work branch; the owner has not confirmed moving it"
                ),
            },
            BranchClass::Busy { reason } => Outcome::Deferred {
                reason: reason.clone(),
            },
            BranchClass::PushBlocked { reason } => Outcome::Blocked {
                reason: reason.clone(),
            },
            BranchClass::NeedsOwner { .. } => self.ask(p, TaskReason::NoWorktree).await?,
            BranchClass::LeaseMismatch { expected, found } => {
                self.ask(
                    p,
                    TaskReason::LeaseFailed {
                        expected: expected.clone(),
                        found: found.clone(),
                    },
                )
                .await?
            }
            BranchClass::NeedsApproval => Outcome::AwaitingApproval {
                request: self
                    .guard
                    .request_push_approval(&self.push_request(p))
                    .await?,
            },
            BranchClass::PendingRetarget { from, to } => self.retarget(p, from, to).await?,
            BranchClass::FastForward | BranchClass::CleanRebase | BranchClass::Conflicts { .. } => {
                self.update(p).await?
            }
        })
    }

    fn push_request(&self, p: &BranchPlan) -> PushRequest {
        PushRequest {
            repository_id: self.repo.id,
            repository: self.repo.full_name(),
            branch: p.branch.clone(),
            employee_id: p.employee_id,
            pr_number: p.pr_number,
            force_with_lease: matches!(p.push, PushPlan::ForceWithLease { .. }),
            base_branch: self.work.to_string(),
            base_sha: self.base_sha.to_string(),
        }
    }

    async fn ask(&self, p: &BranchPlan, reason: TaskReason) -> SyncResult<Outcome> {
        let Some(employee) = p.employee_id else {
            return Ok(Outcome::Blocked {
                reason: "no owning employee to ask".into(),
            });
        };
        let request = RebaseTaskRequest {
            repository_id: self.repo.id,
            repository: self.repo.full_name(),
            branch: p.branch.clone(),
            base_branch: self.work.to_string(),
            base_sha: self.base_sha.to_string(),
            pr_number: p.pr_number,
            employee_id: employee,
            origin_task: p.task_id,
            worktree_path: p.worktree_path.clone(),
            reason,
        };
        ask_employee(self.store, self.tasks, &request, self.now).await
    }

    async fn retarget(&self, p: &BranchPlan, from: &str, to: &str) -> SyncResult<Outcome> {
        let Some(pr_number) = p.pr_number else {
            // No PR: only the branch's base changes; it is updated from now on.
            self.store
                .mark_retarget_done(self.repo.id, &p.branch, self.now)
                .await?;
            return Ok(Outcome::Deferred {
                reason: format!("moved from '{from}' to '{to}'; updated on the next sync"),
            });
        };
        let request = RetargetRequest {
            repository_id: self.repo.id,
            repository: self.repo.full_name(),
            branch: p.branch.clone(),
            pr_number,
            from: from.to_string(),
            to: to.to_string(),
        };
        Ok(match self.guard.retarget_pull_request(&request).await? {
            RetargetResult::Done => {
                self.store
                    .mark_retarget_done(self.repo.id, &p.branch, self.now)
                    .await?;
                Outcome::Deferred {
                    reason: format!("PR #{pr_number} now targets '{to}'; updated on the next sync"),
                }
            }
            RetargetResult::Unsupported { reason } => Outcome::Blocked {
                reason: format!("PR #{pr_number} could not be retargeted: {reason}"),
            },
        })
    }

    async fn update(&self, p: &BranchPlan) -> SyncResult<Outcome> {
        let Some(path) = &p.worktree_path else {
            return self.ask(p, TaskReason::NoWorktree).await;
        };
        // The plan may be minutes old: never rebase under a run that started since.
        if let Some(id) = p.worktree_id
            && let Some(w) =
                aai_git::WorktreeManager::new(self.store.pool.clone(), self.cli.clone(), path)
                    .get(id)
                    .await?
            && let Some(reason) = self.guard.worktree_busy(&w).await?
        {
            return Ok(Outcome::Deferred { reason });
        }
        let git = self.cli.open(path).await?;
        if !git.status().await?.is_clean() {
            return Ok(Outcome::Deferred {
                reason: "the worktree has uncommitted changes".into(),
            });
        }
        let merge = |message: Option<String>| MergeOptions {
            no_ff: false,
            message,
            identity: Some(self.identity.clone()),
            abort_on_conflict: true,
        };
        let (how, conflicts) = match (&p.class, self.settings.strategy) {
            (BranchClass::FastForward, _) => (
                UpdateKind::FastForward,
                merge_files(git.merge(self.base_sha, &merge(None)).await?),
            ),
            (_, UpdateStrategy::Merge) => {
                let msg = format!("Merge '{}' into {}", self.work, p.branch);
                (
                    UpdateKind::Merged,
                    merge_files(git.merge(self.base_sha, &merge(Some(msg))).await?),
                )
            }
            (_, UpdateStrategy::Rebase) => match git.rebase(self.base_sha, self.identity).await? {
                RebaseOutcome::Conflicted { files } => (UpdateKind::Rebased, Some(files)),
                RebaseOutcome::Rebased { .. } | RebaseOutcome::UpToDate => {
                    (UpdateKind::Rebased, None)
                }
            },
        };
        if let Some(files) = conflicts {
            if !git.status().await?.is_clean() {
                return Ok(Outcome::Failed {
                    error: "the update stopped on conflicts and the worktree is not clean after aborting".into(),
                });
            }
            return self.ask(p, TaskReason::Conflicts { files }).await;
        }
        let head = git.head_commit().await?;
        if matches!(p.push, PushPlan::None) || p.remote_head.as_deref() == Some(head.as_str()) {
            return Ok(Outcome::Updated {
                how,
                head,
                pushed: false,
            });
        }
        // A forced push is leased on the exact remote head the plan recorded:
        // anything pushed since (even if fetched meanwhile) makes it fail.
        let pushed = match &p.push {
            PushPlan::ForceWithLease { expected } => {
                self.git
                    .push_with_lease_onto(self.repo, path, &p.branch, self.work, expected)
                    .await
            }
            _ => {
                self.git
                    .push_onto(self.repo, path, &p.branch, self.work, false)
                    .await
            }
        };
        match pushed {
            Ok(_) => {
                self.store
                    .put_lease(self.repo.id, &p.branch, &head, self.now)
                    .await?;
                Ok(Outcome::Updated {
                    how,
                    head,
                    pushed: true,
                })
            }
            Err(GitError::PushRejected(found)) => {
                let expected = p.remote_head.clone().unwrap_or_default();
                self.ask(
                    p,
                    TaskReason::LeaseFailed {
                        expected,
                        found: clip(&found, 200),
                    },
                )
                .await
            }
            Err(GitError::PolicyDenied { report, .. }) => Ok(Outcome::Blocked {
                reason: format!(
                    "updated locally; push refused by the repository policy: {}",
                    report.summary()
                ),
            }),
            Err(e) => Ok(failed(format!("updated locally; push failed: {e}"))),
        }
    }
}

fn merge_files(outcome: MergeOutcome) -> Option<Vec<String>> {
    match outcome {
        MergeOutcome::Conflicted { files, .. } => Some(files),
        _ => None,
    }
}
