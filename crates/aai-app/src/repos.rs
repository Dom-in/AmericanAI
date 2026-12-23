//! Repository sync (aai-reposync) and CI watch (aai-ciwatch), wired into the
//! application, plus connecting repositories and applying template
//! repository defaults.
//!
//! [`RepoServices`] is built once in `AppCore::assemble`. The guards
//! (`repos/guard.rs`) read the same emergency-stop flag, scoped pauses, run
//! registry and notifications as the rest of the app; pushes the company's
//! approval policy holds and stale-branch cleanups go to an owner-approval
//! queue (`repos/approvals.rs`, migration 0053). Both services are ticked
//! by [`AppCore::spawn_repo_ticks`] from `background`, which also forwards
//! opened pull requests and new CI failures to owner hooks
//! (`repos/events.rs`).
//!
//! Owner actions take the session's [`Actor`]: the role check and the audit
//! entry are here, the "only a person" check is in aai-reposync as well.

mod account_connect;
mod actions;
mod approvals;
mod company;
mod connect;
mod events;
pub(crate) mod finish;
mod forgejo_account;
mod github_account;
mod guard;
mod guide;
mod pr_comments;
mod proposals;
pub(crate) mod publish_grants;
mod template;

/// The crates' types, for the command layer (which does not depend on them directly).
pub use aai_ciwatch as ci;
pub use aai_reposync as sync;
pub use actions::RepoApprovalOutcome;
pub use approvals::{RepoApproval, RepoApprovalKind, RepoApprovalStatus};
pub use company::{RepositoryAssignment, RepositoryForgotten, RepositoryHold};
pub use connect::{ConnectRepositoryInput, ConnectedRepository};
pub use events::{ci_failed_event, pr_opened_signal};
pub use finish::RepoFinishChoice;
pub use forgejo_account::{
    FORGEJO_SCOPES, ForgejoConnection, ForgejoRefusal, ForgejoTokensFor, looks_like_forgejo_token,
};
pub use github_account::{GithubConnection, GithubPage, GithubRefusal};
pub use guide::{
    GuideBlocker, GuideEmployee, GuideFor, GuidePrState, GuideProblem, GuidePullRequest,
    GuideRepository, GuideStep, GuideStepId, GuideTask, PullRequestGuide,
};
pub use proposals::PullRequestView;
pub use template::{TemplateExtrasReport, defaults_for_repository, settings_patch};

use crate::AppCore;
use aai_ciwatch::{
    CiError, CiWatcher, PrCiStatus, RepoSyncSelection, StoredAccountClients, TaskServiceSink,
    WatchSettings,
};
use aai_core::{CoreError, CoreResult};
use aai_git::RepositoryId;
use aai_reposync::{
    OpenAgentBranch, RepoSync, RepoSyncView, StaleBranch, SyncError, SyncPlan, SyncRun,
    TaskServiceRebaseTasks, WorkBranchPreview,
};
use aai_security::{Action, Actor, Resource};
use std::sync::Arc;
use std::time::Duration;

/// How often the background checks which repositories and PRs are due.
pub const REPO_TICK_INTERVAL: Duration = Duration::from_secs(60);

/// Repository sync and CI watch. Cheap to clone.
#[derive(Clone)]
pub struct RepoServices {
    pub sync: Arc<RepoSync>,
    pub ci: Arc<CiWatcher>,
    /// Automations started by GitHub (see `automations::github`).
    pub(crate) github: crate::automations::github::GitHubWatches,
    /// Updates posted to Discord channels (see `update_posts`).
    pub(crate) posts: crate::update_posts::UpdatePostState,
    approvals: approvals::ApprovalStore,
}

/// What `RepoServices::new` is built from.
pub(crate) struct RepoParts<'a> {
    pub db: &'a aai_storage::Db,
    pub git: aai_git::GitService,
    pub tokens: Arc<dyn aai_git::TokenStore>,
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
        let rebase_tasks = Arc::new(TaskServiceRebaseTasks::new(p.tasks.clone(), pool.clone()));
        let sync = Arc::new(RepoSync::new(
            p.db,
            p.git.clone(),
            guards.clone(),
            rebase_tasks,
        ));
        let clients = Arc::new(StoredAccountClients::new(pool.clone(), p.tokens));
        let github = crate::automations::github::GitHubWatches::new(pool.clone(), clients.clone());
        let posts = crate::update_posts::UpdatePostState::new(pool.clone(), clients.clone());
        let ci = Arc::new(CiWatcher::new(
            pool.clone(),
            clients,
            Arc::new(TaskServiceSink::new(p.tasks, pool.clone())),
            guards.clone(),
            guards,
            Arc::new(RepoSyncSelection::new(pool)),
        ));
        Self {
            sync,
            ci,
            github,
            posts,
            approvals,
        }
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
        SyncError::EmergencyStop => crate::stop_refusal("emergency stop is engaged"),
        SyncError::Busy(m) => CoreError::Conflict(m),
        SyncError::App(m) => CoreError::Internal(m),
    }
}

/// Map a CI watch error onto the app's error codes.
pub fn ci_err(e: CiError) -> CoreError {
    let m = e.to_string();
    match e {
        CiError::NotFound(_) => CoreError::not_found("pull request", m),
        CiError::Invalid(_) => CoreError::Invalid(m),
        CiError::Forbidden(_) | CiError::Auth(_) => CoreError::PermissionDenied(m),
        CiError::Storage(_) => CoreError::Storage(m),
        CiError::RateLimited { .. }
        | CiError::Http { .. }
        | CiError::Network(_)
        | CiError::Decode(_)
        | CiError::MissingCredential(_) => CoreError::Provider(m),
        CiError::App(_) => CoreError::Internal(m),
    }
}

fn parse_repo(id: &str) -> CoreResult<RepositoryId> {
    id.parse()
        .map_err(|_| CoreError::Invalid(format!("'{id}' is not a repository id")))
}

impl AppCore {
    /// Only a person with the settings permission changes repository sync.
    pub(crate) async fn require_repo_owner(&self, actor: &Actor) -> CoreResult<()> {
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

    pub async fn ci_watch_status(&self, repo: &str) -> CoreResult<Vec<PrCiStatus>> {
        let id = parse_repo(repo)?;
        self.repos
            .ci
            .status_for_repository(id)
            .await
            .map_err(ci_err)
    }

    pub async fn ci_watch_pr_status(&self, repo: &str, pr: u64) -> CoreResult<Option<PrCiStatus>> {
        let id = parse_repo(repo)?;
        self.repos.ci.status(id, pr).await.map_err(ci_err)
    }

    pub async fn ci_watch_settings(&self, repo: &str) -> CoreResult<WatchSettings> {
        let id = parse_repo(repo)?;
        self.repos.ci.store().settings(id).await.map_err(ci_err)
    }

    // ---- background -------------------------------------------------------------

    /// One pass of every tick. Each is bounded and returns; errors are logged.
    pub async fn repo_tick(&self) {
        let now = aai_core::now();
        match self.repos.sync.tick(now).await {
            Ok(report) => tracing::debug!(?report, "repository sync tick"),
            Err(e) => tracing::warn!(error = %e, "repository sync tick failed"),
        }
        match self.repos.ci.tick(now).await {
            Ok(report) => {
                for (repo, error) in &report.errors {
                    tracing::warn!(%repo, %error, "CI watch could not check a repository");
                }
                for (repo, pr, outcome) in &report.prs {
                    if let Err(error) = outcome {
                        tracing::warn!(%repo, pr, %error, "CI watch could not check a pull request");
                    }
                }
                for (repo, pr, outcome) in &report.comments {
                    if let Err(error) = outcome {
                        tracing::warn!(%repo, pr, %error, "review comments could not be checked");
                    }
                }
                self.announce_ci_failures(&report);
                tracing::debug!(?report, "CI watch tick");
            }
            Err(e) => tracing::warn!(error = %e, "CI watch tick failed"),
        }
        match self.github_watch_tick(now).await {
            Ok(report) => tracing::debug!(?report, "GitHub automations tick"),
            Err(e) => tracing::warn!(error = %e, "GitHub automations tick failed"),
        }
        match self.start_waiting_for_repository().await {
            Ok(started) if !started.is_empty() => {
                tracing::info!(
                    count = started.len(),
                    "tasks that waited for a repository started again"
                )
            }
            Ok(_) => {}
            Err(e) => {
                tracing::warn!(error = %e, "tasks waiting for a repository could not be checked")
            }
        }
        match self.merge_tick(now).await {
            Ok(report) => tracing::debug!(?report, "merge tick"),
            Err(e) => tracing::warn!(error = %e, "merge tick failed"),
        }
    }

    /// Tick repository sync and CI watch every `every`. Called from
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
