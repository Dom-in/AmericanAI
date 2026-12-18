//! Sync plans ("what would happen now") and outcomes (what did happen).

use crate::model::{RepoSyncSettings, UpdateStrategy};
use aai_core::id::{EmployeeId, TaskId};
use aai_git::{RepositoryId, WorktreeId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Trigger {
    Schedule,
    Manual,
}

impl Trigger {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Schedule => "schedule",
            Self::Manual => "manual",
        }
    }
}

/// How a branch's new head would reach the remote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PushPlan {
    /// The branch was never pushed: only the worktree is updated.
    None,
    /// An ordinary push (fast-forward or merge commit).
    Plain,
    /// `--force-with-lease`; the remote must still be at `expected`.
    ForceWithLease { expected: String },
}

/// What a sync would do with one branch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "class", rename_all = "snake_case")]
pub enum BranchClass {
    UpToDate,
    /// The branch has no commits of its own: it just moves to the new base.
    FastForward,
    /// No file is changed on both sides: a rebase (or merge) is expected to apply cleanly.
    CleanRebase,
    /// These files changed on both sides. Predicted from the changed-file
    /// sets; the real rebase decides, and is aborted cleanly if it stops.
    Conflicts {
        files: Vec<String>,
    },
    /// A run is using the worktree, the employee is paused, or the worktree
    /// has uncommitted changes. Deferred, never rebased underneath.
    Busy {
        reason: String,
    },
    /// Never touched: no owning employee, the base/default branch, or a protected branch.
    NotAgentOwned {
        reason: String,
    },
    /// Needs the owning employee (e.g. an open PR with no active worktree).
    NeedsOwner {
        reason: String,
    },
    /// The remote branch moved to a commit this crate did not push and the
    /// agent's worktree does not contain: someone else pushed.
    LeaseMismatch {
        expected: String,
        found: String,
    },
    /// The repository policy forbids the push the update needs.
    PushBlocked {
        reason: String,
    },
    /// The application's approval policy wants a person to approve the push.
    NeedsApproval,
    /// Based on another branch than the work branch (e.g. an open PR left on
    /// the previous work branch). Left alone until the owner confirms a retarget.
    OtherBase {
        base: String,
    },
    /// The owner confirmed moving this PR to the work branch; the PR's target
    /// is changed first (through the application), the update follows.
    PendingRetarget {
        from: String,
        to: String,
    },
}

/// One branch in a [`SyncPlan`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchPlan {
    pub branch: String,
    pub worktree_id: Option<WorktreeId>,
    pub worktree_path: Option<PathBuf>,
    pub employee_id: Option<EmployeeId>,
    pub task_id: Option<TaskId>,
    pub pr_number: Option<u64>,
    /// Local head of the branch, when it has a worktree.
    pub head: Option<String>,
    /// `origin/<branch>` after the fetch, when the branch was pushed.
    pub remote_head: Option<String>,
    pub class: BranchClass,
    pub push: PushPlan,
}

/// "What would happen now" for one repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncPlan {
    pub repository_id: RepositoryId,
    /// The settings the plan was made with (work branch, mode, strategy,
    /// branch creation), so the preview shows them.
    pub settings: RepoSyncSettings,
    /// The work branch.
    pub base_branch: String,
    /// `refs/remotes/<remote>/<work branch>`.
    pub base_ref: String,
    pub base_sha: String,
    pub strategy: UpdateStrategy,
    pub branches: Vec<BranchPlan>,
    /// The clone's own work branch (and, in fork mode, the fork's).
    pub work_branch_sync: WorkBranchSync,
    /// Agent branches whose PR was merged or closed (cleanup needs approval).
    pub stale_branches: Vec<crate::branches::StaleBranch>,
    pub generated_at: DateTime<Utc>,
}

/// Why an employee was asked to rebase.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TaskReason {
    /// The rebase or merge stopped on conflicts in these files (repository
    /// content: file names are data).
    Conflicts { files: Vec<String> },
    /// The remote branch holds commits this crate did not push.
    LeaseFailed { expected: String, found: String },
    /// An open PR without an active worktree.
    NoWorktree,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateKind {
    FastForward,
    Rebased,
    Merged,
}

/// What a sync did with one branch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Outcome {
    UpToDate,
    Updated {
        how: UpdateKind,
        head: String,
        pushed: bool,
    },
    Deferred {
        reason: String,
    },
    /// The owning employee was asked to rebase. `created` is false when an
    /// open task for the branch already existed (deduplicated).
    RebaseTask {
        reason: TaskReason,
        task_id: TaskId,
        created: bool,
    },
    AwaitingApproval {
        request: String,
    },
    Blocked {
        reason: String,
    },
    NotAgentOwned {
        reason: String,
    },
    Failed {
        error: String,
    },
}

impl Outcome {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::UpToDate => "up_to_date",
            Self::Updated { .. } => "updated",
            Self::Deferred { .. } => "deferred",
            Self::RebaseTask { .. } => "rebase_task",
            Self::AwaitingApproval { .. } => "awaiting_approval",
            Self::Blocked { .. } => "blocked",
            Self::NotAgentOwned { .. } => "not_agent_owned",
            Self::Failed { .. } => "failed",
        }
    }

    /// Whether a later sync to the same base must look at the branch again.
    pub fn needs_retry(&self) -> bool {
        matches!(
            self,
            Self::Deferred { .. } | Self::AwaitingApproval { .. } | Self::Failed { .. }
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchOutcome {
    pub branch: String,
    pub pr_number: Option<u64>,
    pub employee_id: Option<EmployeeId>,
    pub worktree_id: Option<WorktreeId>,
    pub outcome: Outcome,
}

/// One entry of a repository's sync history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncRun {
    pub id: uuid::Uuid,
    pub repository_id: RepositoryId,
    pub trigger: Trigger,
    pub base_branch: String,
    pub base_sha: String,
    pub strategy: UpdateStrategy,
    /// Settings in force for this run.
    pub settings: RepoSyncSettings,
    pub started_at: DateTime<Utc>,
    pub finished_at: DateTime<Utc>,
    pub outcomes: Vec<BranchOutcome>,
}

/// Keeping the clone's checked-out work branch current: fast-forward only,
/// only when clean. In fork mode the fork's work branch (`origin/<work>`) is
/// then fast-forwarded to upstream with a plain push.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "class", rename_all = "snake_case")]
pub enum WorkBranchSync {
    UpToDate,
    FastForward {
        from: String,
        to: String,
        /// Fork mode: also push the new head to the fork's work branch.
        push_to_fork: bool,
    },
    /// Not done (diverged, clone on another branch or dirty, or the policy
    /// protects the fork's work branch). Agent branches are still updated:
    /// they are rebased onto the remote work branch, not the clone's.
    Blocked {
        reason: String,
    },
}
