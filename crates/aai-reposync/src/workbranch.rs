//! The clone's own work branch: fast-forward the checkout to the remote work
//! branch, and in fork mode also fast-forward the fork's work branch to
//! upstream. Never a merge commit, never a force, never on a dirty checkout.

use crate::branches::is_protected;
use crate::error::SyncResult;
use crate::model::{PUSH_REMOTE, RemoteMode, RepoSyncSettings};
use crate::outcome::{BranchOutcome, Outcome, UpdateKind, WorkBranchSync};
use crate::probe::remote_head;
use aai_git::local::{MergeOptions, MergeOutcome};
use aai_git::{ConnectedRepo, GitService, Identity, Repo};

fn blocked(reason: impl Into<String>) -> WorkBranchSync {
    WorkBranchSync::Blocked {
        reason: reason.into(),
    }
}

pub(crate) async fn plan(
    clone: &Repo,
    repo: &ConnectedRepo,
    settings: &RepoSyncSettings,
    work: &str,
    base_sha: &str,
) -> SyncResult<WorkBranchSync> {
    let fork = matches!(settings.mode, RemoteMode::Fork { .. });
    if fork {
        if let Some(o) = remote_head(clone, PUSH_REMOTE, work).await?
            && o != base_sha
            && clone.merge_base(&o, base_sha).await?.as_deref() != Some(o.as_str())
        {
            return Ok(blocked(format!(
                "the fork's '{work}' has commits upstream does not; it is left alone"
            )));
        }
        if is_protected(&repo.policy, work) && !repo.policy.allow_direct_push {
            return Ok(blocked(format!(
                "the repository policy protects '{work}', so the fork's copy is not pushed"
            )));
        }
    }
    let current = clone.current_branch().await?;
    if current.as_deref() != Some(work) {
        return Ok(blocked(format!(
            "the clone has '{}' checked out, not the work branch '{work}'",
            current.unwrap_or_else(|| "a detached HEAD".into())
        )));
    }
    let head = clone.head_commit().await?;
    let fork_behind =
        fork && remote_head(clone, PUSH_REMOTE, work).await?.as_deref() != Some(base_sha);
    if head == base_sha && !fork_behind {
        return Ok(WorkBranchSync::UpToDate);
    }
    if clone.merge_base(&head, base_sha).await?.as_deref() != Some(head.as_str()) {
        return Ok(blocked(format!(
            "the clone's '{work}' has local commits; it is not fast-forwarded"
        )));
    }
    if !clone.status().await?.is_clean() {
        return Ok(blocked("the clone has uncommitted changes"));
    }
    Ok(WorkBranchSync::FastForward {
        from: head,
        to: base_sha.to_string(),
        push_to_fork: fork,
    })
}

pub(crate) async fn execute(
    clone: &Repo,
    git: &GitService,
    repo: &ConnectedRepo,
    work: &str,
    plan: &WorkBranchSync,
    identity: &Identity,
) -> Option<BranchOutcome> {
    let outcome = match plan {
        WorkBranchSync::UpToDate => return None,
        WorkBranchSync::Blocked { reason } => Outcome::Blocked {
            reason: reason.clone(),
        },
        WorkBranchSync::FastForward {
            to, push_to_fork, ..
        } => match fast_forward(clone, git, repo, work, to, *push_to_fork, identity).await {
            Ok(o) => o,
            Err(e) => Outcome::Failed {
                error: crate::error::clip(&e.to_string(), 1000),
            },
        },
    };
    Some(BranchOutcome {
        branch: work.to_string(),
        pr_number: None,
        employee_id: None,
        worktree_id: None,
        outcome,
    })
}

async fn fast_forward(
    clone: &Repo,
    git: &GitService,
    repo: &ConnectedRepo,
    work: &str,
    to: &str,
    push_to_fork: bool,
    identity: &Identity,
) -> SyncResult<Outcome> {
    let opts = MergeOptions {
        no_ff: false,
        message: None,
        identity: Some(identity.clone()),
        abort_on_conflict: true,
    };
    match clone.merge(to, &opts).await? {
        MergeOutcome::FastForward { .. } | MergeOutcome::AlreadyUpToDate => {}
        other => {
            return Ok(Outcome::Failed {
                error: format!("expected a fast-forward of '{work}', got {other:?}"),
            });
        }
    }
    let head = clone.head_commit().await?;
    if push_to_fork {
        git.push_onto(repo, clone.dir(), work, work, false).await?;
    }
    Ok(Outcome::Updated {
        how: UpdateKind::FastForward,
        head,
        pushed: push_to_fork,
    })
}
