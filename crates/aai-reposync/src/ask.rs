//! Asking the owning employee to rebase, at most one open task per branch.

use crate::error::SyncResult;
use crate::guard::{RebaseTaskRequest, RebaseTasks};
use crate::outcome::{Outcome, TaskReason};
use crate::store::Store;
use crate::store::tasks::{ClaimResult, NewClaim};
use chrono::{DateTime, Utc};

/// A claim without a task older than this is treated as abandoned (the
/// process died between claiming and creating).
const ABANDONED_CLAIM_MINUTES: i64 = 10;

fn reason_text(r: &TaskReason) -> &'static str {
    match r {
        TaskReason::Conflicts { .. } => "conflicts",
        TaskReason::LeaseFailed { .. } => "lease_failed",
        TaskReason::NoWorktree => "no_worktree",
    }
}

/// Create the task unless an open one already exists for the branch.
pub(crate) async fn ask_employee(
    store: &Store,
    tasks: &dyn RebaseTasks,
    request: &RebaseTaskRequest,
    now: DateTime<Utc>,
) -> SyncResult<Outcome> {
    let claim = NewClaim {
        repo: request.repository_id,
        branch: &request.branch,
        pr_number: request.pr_number,
        employee: request.employee_id,
        base_sha: &request.base_sha,
        reason: reason_text(&request.reason),
    };
    // Two rounds at most: an existing claim whose task is finished is closed,
    // then one fresh claim is taken.
    for _ in 0..2 {
        match store.claim_rebase_task(&claim, now).await? {
            ClaimResult::Claimed(id) => {
                return match tasks.create(request).await {
                    Ok(task_id) => {
                        store.attach_task(id, task_id).await?;
                        Ok(Outcome::RebaseTask {
                            reason: request.reason.clone(),
                            task_id,
                            created: true,
                        })
                    }
                    Err(e) => {
                        store.release_claim(id).await?;
                        Ok(Outcome::Failed {
                            error: format!("could not create the rebase task: {e}"),
                        })
                    }
                };
            }
            ClaimResult::Existing(open) => match open.task_id {
                Some(task_id) if tasks.is_open(task_id).await? => {
                    return Ok(Outcome::RebaseTask {
                        reason: request.reason.clone(),
                        task_id,
                        created: false,
                    });
                }
                Some(_) => store.close_claim(open.id, now).await?,
                None if now - open.created_at
                    > chrono::Duration::minutes(ABANDONED_CLAIM_MINUTES) =>
                {
                    store.close_claim(open.id, now).await?
                }
                None => {
                    return Ok(Outcome::Deferred {
                        reason: "a rebase task for this branch is being created".into(),
                    });
                }
            },
        }
    }
    Ok(Outcome::Deferred {
        reason: "the rebase task claim changed while it was read; retrying on the next sync".into(),
    })
}
