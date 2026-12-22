//! [`RepoSync`]: the entry point the application holds.

use crate::error::{SyncError, SyncResult};
use crate::execute::ExecCtx;
use crate::guard::{RebaseTasks, SyncGuard};
use crate::model::require_person;
use crate::model::{PUSH_REMOTE, RemoteMode, RepoSyncSettings, RepoSyncView};
use crate::outcome::{SyncPlan, SyncRun, Trigger};
use crate::plan::{PlanCtx, targets};
use crate::probe::{BaseProbe, FetchProbe, ProbeError, remote_head};
use crate::store::Store;
use crate::workbranch;
use aai_git::{ConnectedRepo, GitCli, GitService, Identity, Repo, RepositoryId, WorktreeManager};
use aai_security::Actor;
use aai_storage::Db;
use chrono::{DateTime, Utc};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

/// Tunables. The defaults suit a desktop.
#[derive(Debug, Clone)]
pub struct RepoSyncConfig {
    /// Committer of rebases and merges made by the sync.
    pub identity: Identity,
    /// Repositories checked per tick, so one tick stays short.
    pub max_repos_per_tick: u32,
    /// Longest back-off after failures.
    pub max_backoff: chrono::Duration,
    /// Consecutive authentication failures before polling stops itself.
    pub auth_failure_limit: u32,
    /// How many PR records per repository are considered.
    pub trace_limit: u32,
}

impl Default for RepoSyncConfig {
    fn default() -> Self {
        Self {
            identity: Identity::new("AmericanAI Repo Sync", "repo-sync@americanai.invalid"),
            max_repos_per_tick: 4,
            max_backoff: chrono::Duration::hours(1),
            auth_failure_limit: 3,
            trace_limit: 500,
        }
    }
}

/// Keeps agent branches, worktrees and PRs of connected repositories up to
/// date with each repository's work branch. Cheap to share behind an `Arc`.
pub struct RepoSync {
    pub(crate) store: Store,
    pub(crate) git: GitService,
    pub(crate) cli: GitCli,
    pub(crate) guard: Arc<dyn SyncGuard>,
    pub(crate) tasks: Arc<dyn RebaseTasks>,
    pub(crate) probe: Arc<dyn BaseProbe>,
    pub(crate) config: RepoSyncConfig,
    pub(crate) tick_lock: tokio::sync::Mutex<()>,
    running: Mutex<HashSet<RepositoryId>>,
}

/// Held while one repository syncs; released on drop.
pub(crate) struct RepoLock<'a> {
    set: &'a Mutex<HashSet<RepositoryId>>,
    id: RepositoryId,
}

impl Drop for RepoLock<'_> {
    fn drop(&mut self) {
        if let Ok(mut s) = self.set.lock() {
            s.remove(&self.id);
        }
    }
}

impl RepoSync {
    pub fn new(
        db: &Db,
        git: GitService,
        guard: Arc<dyn SyncGuard>,
        tasks: Arc<dyn RebaseTasks>,
    ) -> Self {
        let cli = git.cli().clone();
        Self {
            store: Store::new(db.pool().clone()),
            probe: Arc::new(FetchProbe::new(git.clone())),
            git,
            cli,
            guard,
            tasks,
            config: RepoSyncConfig::default(),
            tick_lock: tokio::sync::Mutex::new(()),
            running: Mutex::new(HashSet::new()),
        }
    }

    /// Replace change detection (tests, or a provider-based probe).
    pub fn with_probe(mut self, probe: Arc<dyn BaseProbe>) -> Self {
        self.probe = probe;
        self
    }

    pub fn with_config(mut self, config: RepoSyncConfig) -> Self {
        self.config = config;
        self
    }

    pub(crate) fn lock_repo(&self, id: RepositoryId) -> SyncResult<RepoLock<'_>> {
        let mut set = self
            .running
            .lock()
            .map_err(|_| SyncError::App("the repository lock table is poisoned".into()))?;
        if !set.insert(id) {
            return Err(SyncError::Busy(format!(
                "repository {id} is already syncing"
            )));
        }
        Ok(RepoLock {
            set: &self.running,
            id,
        })
    }

    pub(crate) async fn clone_of(&self, repo: &ConnectedRepo) -> SyncResult<Repo> {
        let dir = repo.local_path.as_ref().ok_or_else(|| {
            SyncError::invalid(format!("{} has no local clone", repo.full_name()))
        })?;
        Ok(self.cli.open(dir).await?)
    }

    pub(crate) fn remotes(settings: &RepoSyncSettings) -> Vec<String> {
        let mut r = vec![PUSH_REMOTE.to_string()];
        if let RemoteMode::Fork {
            upstream_remote, ..
        } = &settings.mode
        {
            r.push(upstream_remote.clone());
        }
        r
    }

    /// Every connected repository with its selection, tick and sync state.
    pub async fn list_repositories(&self) -> SyncResult<Vec<RepoSyncView>> {
        let mut out = Vec::new();
        let accounts = self.git.list_accounts().await?;
        for repo in self.git.list_repositories().await? {
            let settings = self.store.settings(repo.id).await?;
            let provider = repo
                .account_id
                .and_then(|id| accounts.iter().find(|a| a.id == id))
                .map(|a| a.provider);
            out.push(RepoSyncView {
                repository_id: repo.id,
                full_name: repo.full_name(),
                provider,
                company_id: repo.company_id,
                project_id: repo.project_id,
                default_branch: repo.default_branch.clone(),
                work_branch: settings.effective_work_branch(&repo),
                has_local_clone: repo.local_path.is_some(),
                state: self.store.state(repo.id).await?,
                pending_conflicts: self.store.open_rebase_tasks(repo.id).await?,
                stale_branches: self.stale_count(&repo).await?,
                settings,
            });
        }
        Ok(out)
    }

    pub async fn settings(&self, repo: RepositoryId) -> SyncResult<RepoSyncSettings> {
        self.store.settings(repo).await
    }

    /// Newest first.
    pub async fn history(&self, repo: RepositoryId, limit: u32) -> SyncResult<Vec<SyncRun>> {
        self.store.history(repo, limit.clamp(1, 200)).await
    }

    /// "What would happen now": fetch, then classify every agent branch.
    /// Changes no worktree, branch or remote branch.
    pub async fn preview(&self, repo_id: RepositoryId) -> SyncResult<SyncPlan> {
        let repo = self.git.get_repository(repo_id).await?;
        let settings = self.store.settings(repo_id).await?;
        let base_sha = self.fetch_base(&repo, &settings).await?;
        let (plan, _) = self
            .make_plan(&repo, &settings, &base_sha, aai_core::now())
            .await?;
        Ok(plan)
    }

    /// Check and sync one repository now, on a person's request. Respects the
    /// emergency stop and every per-branch rule; ignores the interval.
    pub async fn sync_now(&self, repo: RepositoryId, actor: &Actor) -> SyncResult<SyncRun> {
        require_person(actor)?;
        if self.guard.emergency_stopped() {
            return Err(SyncError::EmergencyStop);
        }
        match self
            .check_repo(repo, aai_core::now(), Trigger::Manual)
            .await?
        {
            crate::scheduler::CheckResult::Synced(run) => Ok(*run),
            other => Err(SyncError::App(format!("sync did not run: {other:?}"))),
        }
    }

    /// Fetch every remote the settings involve.
    pub(crate) async fn fetch_remotes(
        &self,
        repo: &ConnectedRepo,
        settings: &RepoSyncSettings,
    ) -> SyncResult<()> {
        self.probe
            .fetch(repo, &Self::remotes(settings))
            .await
            .map_err(|e| match e {
                ProbeError::Auth(m) => SyncError::Git(aai_git::GitError::Auth(m)),
                ProbeError::Failed(m) => SyncError::App(m),
            })
    }

    pub(crate) async fn fetch_base(
        &self,
        repo: &ConnectedRepo,
        settings: &RepoSyncSettings,
    ) -> SyncResult<String> {
        self.fetch_remotes(repo, settings).await?;
        self.base_head(repo, settings).await
    }

    pub(crate) async fn base_head(
        &self,
        repo: &ConnectedRepo,
        settings: &RepoSyncSettings,
    ) -> SyncResult<String> {
        let work = settings.effective_work_branch(repo);
        let remote = settings.mode.base_remote();
        remote_head(&self.clone_of(repo).await?, remote, &work)
            .await?
            .ok_or_else(|| SyncError::invalid(format!("work branch '{work}' is not on '{remote}'")))
    }

    pub(crate) async fn make_plan(
        &self,
        repo: &ConnectedRepo,
        settings: &RepoSyncSettings,
        base_sha: &str,
        now: DateTime<Utc>,
    ) -> SyncResult<(SyncPlan, Repo)> {
        let clone = self.clone_of(repo).await?;
        let work = settings.effective_work_branch(repo);
        let worktrees =
            WorktreeManager::new(self.store.pool.clone(), self.cli.clone(), clone.dir())
                .list(clone.dir())
                .await?;
        let traces = self
            .git
            .trace()
            .for_repository(repo.id, self.config.trace_limit)
            .await?;
        let ctx = PlanCtx {
            repo,
            settings,
            work: work.clone(),
            base_sha: base_sha.to_string(),
            cli: &self.cli,
            store: &self.store,
            guard: self.guard.as_ref(),
            retargets: self.store.retargets(repo.id).await?,
        };
        let mut branches = Vec::new();
        for (branch, target) in targets(worktrees, traces) {
            branches.push(ctx.classify(&branch, &target).await?);
        }
        let plan = SyncPlan {
            repository_id: repo.id,
            settings: settings.clone(),
            base_branch: work.clone(),
            base_ref: settings.base_ref(repo),
            base_sha: base_sha.to_string(),
            strategy: settings.strategy,
            work_branch_sync: workbranch::plan(&clone, repo, settings, &work, base_sha).await?,
            stale_branches: self.stale_branches_of(repo).await?,
            branches,
            generated_at: now,
        };
        Ok((plan, clone))
    }

    /// Plan and carry out a sync to `base_sha`, and record it in the history.
    pub(crate) async fn run_sync(
        &self,
        repo: &ConnectedRepo,
        settings: &RepoSyncSettings,
        base_sha: &str,
        trigger: Trigger,
        now: DateTime<Utc>,
    ) -> SyncResult<SyncRun> {
        let (plan, clone) = self.make_plan(repo, settings, base_sha, now).await?;
        let mut outcomes = Vec::new();
        if !self.guard.emergency_stopped()
            && let Some(o) = workbranch::execute(
                &clone,
                &self.git,
                repo,
                &plan.base_branch,
                &plan.work_branch_sync,
                &self.config.identity,
            )
            .await
        {
            outcomes.push(o);
        }
        let exec = ExecCtx {
            repo,
            settings,
            work: &plan.base_branch,
            base_sha,
            git: &self.git,
            cli: &self.cli,
            store: &self.store,
            guard: self.guard.as_ref(),
            tasks: self.tasks.as_ref(),
            identity: &self.config.identity,
            now,
        };
        for p in &plan.branches {
            outcomes.push(exec.run(p).await);
        }
        let run = SyncRun {
            id: uuid::Uuid::now_v7(),
            repository_id: repo.id,
            trigger,
            base_branch: plan.base_branch.clone(),
            base_sha: base_sha.to_string(),
            strategy: settings.strategy,
            settings: settings.clone(),
            started_at: now,
            finished_at: aai_core::now().max(now),
            outcomes,
        };
        self.store.insert_run(&run).await?;
        Ok(run)
    }
}
