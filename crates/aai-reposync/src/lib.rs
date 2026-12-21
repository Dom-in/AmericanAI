//! AmericanAI repository sync.
//!
//! On the Repositories screen the owner picks which connected repositories
//! agents work on, which branch is the **work branch** (e.g. `dev`), whether
//! agents push to the repository directly or to the owner's fork, whether
//! agents may create a fresh branch per task, and whether the repository is
//! **kept up to date**. For a kept-up-to-date repository, when the work
//! branch moves:
//!
//! 1. the clone's checked-out work branch is fast-forwarded (and, in fork
//!    mode, the fork's work branch is fast-forwarded to upstream);
//! 2. every agent worktree/branch on the work branch is rebased (or merged)
//!    onto it, and pushed when it was pushed before (`--force-with-lease`
//!    against the head last seen, only on agent-owned branches, only when the
//!    repository policy allows and after any approval the company requires);
//! 3. when that cannot be done (conflicts, someone else pushed, no worktree),
//!    the owning employee gets one task to rebase by hand.
//!
//! A branch a run is using is deferred, never rebased underneath. The
//! owner's branches, the work branch, the default branch and protected
//! branches are never touched. Nothing here merges a pull request, opens
//! one, or deletes a branch.
//!
//! Change detection is polling (`git fetch` through aai-git). Webhooks need a
//! public endpoint a desktop application does not have.

mod ask;
pub mod branch_api;
pub mod branches;
pub mod cleanup;
pub mod error;
mod execute;
pub mod guard;
pub mod model;
pub mod outcome;
mod plan;
pub mod probe;
mod scheduler;
mod service;
mod settings;
mod store;
mod task_sink;
mod workbranch;

pub use branch_api::{AgentWorkBase, BranchAssignmentRecord};
pub use branches::{BranchPermission, BranchVars, StaleBranch};
pub use cleanup::{BranchCleanup, CleanupRequest, CleanupResult, CleanupStatus};
pub use error::{SyncError, SyncResult};
pub use guard::{
    ApprovalTicket, CleanupApproval, NoticeKind, OwnerNotice, PushRequest, RebaseTaskRequest,
    RebaseTasks, RetargetRequest, RetargetResult, SyncGuard,
};
pub use model::{
    ActorRecord, OpenAgentBranch, PollState, RemoteMode, RepoSyncSettings, RepoSyncView,
    RetargetConfirmation, SettingsChange, SettingsPatch, UpdateStrategy, WorkBranchPreview,
    require_person,
};
pub use outcome::{
    BranchClass, BranchOutcome, BranchPlan, Outcome, PushPlan, SyncPlan, SyncRun, TaskReason,
    Trigger, UpdateKind, WorkBranchSync,
};
pub use probe::{BaseProbe, FetchProbe, ProbeError};
pub use scheduler::{CheckResult, TickReport};
pub use service::{RepoSync, RepoSyncConfig};
pub use settings::SettingsReader;
pub use task_sink::TaskServiceRebaseTasks;
