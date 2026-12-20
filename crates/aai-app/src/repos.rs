//! Repository sync (aai-reposync), wired into the application, plus
//! connecting repositories.
//!
//! [`RepoServices`] is built once in `AppCore::assemble`. The guards
//! (`repos/guard.rs`) read the same emergency-stop flag, scoped pauses, run
//! registry and notifications as the rest of the app; pushes the company's
//! approval policy holds and stale-branch cleanups go to an owner-approval
//! queue (`repos/approvals.rs`, migration 0053). The sync is ticked by
//! [`AppCore::spawn_repo_ticks`] from `background`, which also forwards
//! opened pull requests to owner hooks (`repos/events.rs`).
//!
//! Owner actions take the session's [`Actor`]: the role check and the audit
//! entry are here, the "only a person" check is in aai-reposync as well.

mod actions;
mod approvals;
mod connect;
mod events;
mod guard;

/// The crates' types, for the command layer (which does not depend on them directly).
pub use aai_reposync as sync;
pub use actions::RepoApprovalOutcome;
pub use approvals::{RepoApproval, RepoApprovalKind, RepoApprovalStatus};
pub use connect::{ConnectRepositoryInput, ConnectedRepository};
pub use events::pr_opened_signal;

use crate::AppCore;
use aai_core::{CoreError, CoreResult};
use aai_git::RepositoryId;
use aai_reposync::{
    OpenAgentBranch, RepoSync, RepoSyncView, StaleBranch, SyncError, SyncPlan, SyncRun,
    TaskServiceRebaseTasks, WorkBranchPreview,
};
use aai_security::{Action, Actor, Resource};
use std::sync::Arc;
use std::time::Duration;

/// How often the background checks which repositories are due.
pub const REPO_TICK_INTERVAL: Duration = Duration::from_secs(60);

/// Repository sync and its approval queue. Cheap to clone.
#[derive(Clone)]
pub struct RepoServices {
    pub sync: Arc<RepoSync>,
    approvals: approvals::ApprovalStore,
}

/// What `RepoServices::new` is built from.
pub(crate) struct RepoParts<'a> {
    pub db: &'a aai_storage::Db,
    pub git: aai_git::GitService,
    pub tasks: aai_tasks::TaskService,
    pub org: aai_org::OrgService,
    pub runs: aai_runtime::RunStore,
    pub notifications: aai_comms::NotificationService,
    pub emergency_stop: Arc<std::sync::atomic::AtomicBool>,
}

impl RepoServices {
    pub(crate) fn new(p: RepoParts<'_>) -> Self {
        let pool = p.db.pool().clone();
        let approvals = approvals::ApprovalStore::new(pool.clone());
        let guards = Arc::new(guard::AppGuards {
            emergency_stop: p.emergency_stop,
            org: p.org,
            runs: p.runs,
            notifications: p.notifications,
            approvals: approvals.clone(),
            git: p.git.clone(),
        });
        let rebase_tasks = Arc::new(TaskServiceRebaseTasks::new(p.tasks, pool));
        let sync = Arc::new(RepoSync::new(p.db, p.git, guards, rebase_tasks));
        Self { sync, approvals }
    }
}

/// Map a sync error onto the app's error codes.
pub fn sync_err(e: SyncError) -> CoreError {
    match e {
        SyncError::Git(g) => g.into(),
        SyncError::Storage(s) => s.into(),
        SyncError::Invalid(m) => CoreError::Invalid(m),
        SyncError::NotFound { entity, id } => CoreError::NotFound { entity, id },
        SyncError::NotAuthorised(m) => CoreError::PermissionDenied(m),
        SyncError::EmergencyStop => CoreError::PermissionDenied("emergency stop is engaged".into()),
        SyncError::Busy(m) => CoreError::Conflict(m),
        SyncError::App(m) => CoreError::Internal(m),
    }
}

fn parse_repo(id: &str) -> CoreResult<RepositoryId> {
    id.parse()
        .map_err(|_| CoreError::Invalid(format!("'{id}' is not a repository id")))
}

impl AppCore {
    /// Only a person with the settings permission changes repository sync.
    async fn require_repo_owner(&self, actor: &Actor) -> CoreResult<()> {
        if !matches!(actor, Actor::Human(_)) {
            return Err(CoreError::PermissionDenied(
                "repository settings are changed by a signed-in person".into(),
            ));
        }
        self.security
            .require(actor, Action::SettingsChange, &Resource::App)
            .await?;
        Ok(())
    }

    // ---- reads ----------------------------------------------------------------

    pub async fn repo_sync_list(&self) -> CoreResult<Vec<RepoSyncView>> {
        self.repos.sync.list_repositories().await.map_err(sync_err)
    }

    pub async fn repo_sync_remote_branches(&self, repo: &str) -> CoreResult<Vec<String>> {
        let id = parse_repo(repo)?;
        self.repos.sync.remote_branches(id).await.map_err(sync_err)
    }

    pub async fn repo_sync_work_branch_preview(
        &self,
        repo: &str,
        to: &str,
    ) -> CoreResult<WorkBranchPreview> {
        let id = parse_repo(repo)?;
        self.repos
            .sync
            .preview_work_branch(id, to)
            .await
            .map_err(sync_err)
    }

    pub async fn repo_sync_agent_branches(&self, repo: &str) -> CoreResult<Vec<OpenAgentBranch>> {
        let id = parse_repo(repo)?;
        self.repos.sync.agent_branches(id).await.map_err(sync_err)
    }

    pub async fn repo_sync_stale_branches(&self, repo: &str) -> CoreResult<Vec<StaleBranch>> {
        let id = parse_repo(repo)?;
        self.repos.sync.stale_branches(id).await.map_err(sync_err)
    }

    /// The dry run: fetches, changes no branch.
    pub async fn repo_sync_preview(&self, repo: &str) -> CoreResult<SyncPlan> {
        let id = parse_repo(repo)?;
        self.repos.sync.preview(id).await.map_err(sync_err)
    }

    pub async fn repo_sync_history(&self, repo: &str, limit: u32) -> CoreResult<Vec<SyncRun>> {
        let id = parse_repo(repo)?;
        self.repos.sync.history(id, limit).await.map_err(sync_err)
    }

    pub async fn repo_approvals(&self, repo: &str, limit: u32) -> CoreResult<Vec<RepoApproval>> {
        let id = parse_repo(repo)?;
        self.repos.approvals.list(id, limit).await
    }

    // ---- background -------------------------------------------------------------

    /// One sync pass. Bounded; errors are logged.
    pub async fn repo_tick(&self) {
        let now = aai_core::now();
        match self.repos.sync.tick(now).await {
            Ok(report) => tracing::debug!(?report, "repository sync tick"),
            Err(e) => tracing::warn!(error = %e, "repository sync tick failed"),
        }
    }

    /// Tick repository sync every `every`. Called from
    /// `spawn_background`. A tick during the emergency stop does nothing.
    pub(crate) fn spawn_repo_ticks(&self, every: Duration) {
        self.spawn_pr_opened_forwarder();
        let core = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(every);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tick.tick().await;
                if core.is_stopped() {
                    continue;
                }
                core.repo_tick().await;
            }
        });
    }
}
