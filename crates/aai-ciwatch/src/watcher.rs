//! The scheduler entry point: [`CiWatcher::tick`].

use crate::comments::{CommentOutcome, CommentSettings};
use crate::error::{CiError, CiResult, truncate};
use crate::model::{CiState, WatchConfig, WatchSettings};
use crate::seams::{ClientFactory, FixTaskSink, OwnerNotifier, RepoSelection, WorkGate};
use crate::store::{CiStore, EnabledRepo, PrRow};
use crate::users::{GitHubUser, find_user};
use aai_core::id::TaskId;
use aai_git::RepositoryId;
use chrono::{DateTime, Utc};
use sqlx::SqlitePool;
use std::sync::Arc;
use std::time::Duration;

/// What polling one PR led to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrOutcome {
    /// The PR was merged or closed; it is no longer watched.
    Closed,
    /// The CI state, with nothing created.
    State(CiState),
    TaskCreated {
        task: TaskId,
        attempt: u32,
    },
    OwnerNotified,
    /// Attempt cap reached and the owner was already told.
    Suppressed,
    /// A failure was found but the employee is paused; retried later.
    Deferred(String),
}

#[derive(Debug, Default)]
pub struct TickReport {
    /// The emergency stop was engaged (at the start or part-way).
    pub stopped: bool,
    /// Another tick was still running; this one did nothing.
    pub busy: bool,
    pub prs: Vec<(RepositoryId, u64, Result<PrOutcome, String>)>,
    /// What checking each PR's review comments led to.
    pub comments: Vec<(RepositoryId, u64, Result<CommentOutcome, String>)>,
    /// Repositories skipped because GitHub asked us to back off.
    pub rate_limited: Vec<RepositoryId>,
    /// Repository-level errors (no client, storage).
    pub errors: Vec<(RepositoryId, String)>,
}

/// Watches CI on agent PRs. Cheap to share behind an `Arc`.
pub struct CiWatcher {
    pub(crate) store: CiStore,
    pub(crate) clients: Arc<dyn ClientFactory>,
    pub(crate) sink: Arc<dyn FixTaskSink>,
    pub(crate) notifier: Arc<dyn OwnerNotifier>,
    pub(crate) gate: Arc<dyn WorkGate>,
    pub(crate) selection: Arc<dyn RepoSelection>,
    pub(crate) config: WatchConfig,
    running: tokio::sync::Mutex<()>,
}

pub(crate) fn after(now: DateTime<Utc>, d: Duration) -> DateTime<Utc> {
    now + chrono::Duration::from_std(d).unwrap_or(chrono::Duration::hours(1))
}

impl CiWatcher {
    pub fn new(
        pool: SqlitePool,
        clients: Arc<dyn ClientFactory>,
        sink: Arc<dyn FixTaskSink>,
        notifier: Arc<dyn OwnerNotifier>,
        gate: Arc<dyn WorkGate>,
        selection: Arc<dyn RepoSelection>,
    ) -> Self {
        Self {
            store: CiStore::new(pool),
            clients,
            sink,
            notifier,
            gate,
            selection,
            config: WatchConfig::default(),
            running: tokio::sync::Mutex::new(()),
        }
    }

    pub fn with_config(mut self, config: WatchConfig) -> Self {
        self.config = config;
        self
    }

    pub fn store(&self) -> &CiStore {
        &self.store
    }

    /// Owner switch for one repository.
    pub async fn set_settings(
        &self,
        repo: RepositoryId,
        settings: WatchSettings,
        now: DateTime<Utc>,
    ) -> CiResult<()> {
        self.store.set_settings(repo, settings, now).await
    }

    /// Owner settings for tasks from review comments. Checks them, and looks
    /// up on GitHub every login that was not listed before; nothing is saved
    /// when one cannot be found. A login that stays listed keeps the account
    /// it was looked up as. Only comments written from now on count for
    /// accounts that were not active before.
    pub async fn set_comment_settings(
        &self,
        repo: RepositoryId,
        settings: CommentSettings,
        now: DateTime<Utc>,
    ) -> CiResult<()> {
        let s = settings.checked()?;
        let (was_enabled, _, before) = self
            .store
            .stored_comment_settings(repo)
            .await?
            .unwrap_or_default();
        let mut users = Vec::with_capacity(s.reviewers.len());
        let mut api = None;
        for login in &s.reviewers {
            if let Some((id, known)) = before.known(login).and_then(|r| Some((r.id?, r))) {
                users.push(GitHubUser {
                    login: known.login.clone(),
                    id,
                });
                continue;
            }
            if api.is_none() {
                api = Some(self.clients.watch_client_for(repo).await?.1);
            }
            if let Some(api) = &api {
                users.push(find_user(api.as_ref(), login).await?);
            }
        }
        let reviewers = before.updated(was_enabled, users, now);
        self.store
            .save_comment_settings(repo, s.enabled, s.max_fix_tasks, &reviewers, now)
            .await
    }

    /// Poll every due PR on enabled, selected repositories once: first CI,
    /// then review comments. Each is bounded by `max_prs_per_tick`; never
    /// loops on its own. Overlapping calls return
    /// `busy` instead of running twice.
    pub async fn tick(&self, now: DateTime<Utc>) -> CiResult<TickReport> {
        let mut report = TickReport::default();
        let Ok(_guard) = self.running.try_lock() else {
            report.busy = true;
            return Ok(report);
        };
        if self.gate.emergency_stopped() {
            report.stopped = true;
            return Ok(report);
        }
        let mut budget = self.config.max_prs_per_tick;
        for er in self.store.enabled_repos().await? {
            if budget == 0 {
                break;
            }
            if self.gate.emergency_stopped() {
                report.stopped = true;
                break;
            }
            if er.rate_limited_until.is_some_and(|t| t > now) {
                report.rate_limited.push(er.repository_id);
                continue;
            }
            match self.selection.selected(er.repository_id).await {
                Ok(true) => {}
                Ok(false) => continue,
                Err(e) => {
                    report.errors.push((er.repository_id, e.to_string()));
                    continue;
                }
            }
            if let Err(e) = self.tick_repo(&er, now, &mut budget, &mut report).await {
                tracing::warn!(repository = %er.repository_id, error = %e, "CI watch failed for repository");
                report.errors.push((er.repository_id, e.to_string()));
            }
        }
        if !report.stopped {
            // Never at the cost of the CI outcomes already in the report.
            if let Err(e) = self.tick_comments(now, &mut report).await {
                tracing::warn!(error = %e, "review comments could not be checked");
            }
        }
        Ok(report)
    }

    async fn tick_repo(
        &self,
        er: &EnabledRepo,
        now: DateTime<Utc>,
        budget: &mut usize,
        report: &mut TickReport,
    ) -> CiResult<()> {
        let repo_id = er.repository_id;
        self.store.discover(repo_id, now).await?;
        let due = self.store.due(repo_id, now, *budget).await?;
        if due.is_empty() {
            return Ok(());
        }
        let (repo, api) = self.clients.watch_client_for(repo_id).await?;
        if er.rate_limited_until.is_some() {
            self.store.set_rate_limited(repo_id, None).await?;
        }
        for row in due {
            if self.gate.emergency_stopped() {
                report.stopped = true;
                return Ok(());
            }
            *budget = budget.saturating_sub(1);
            let pr = row.pr_number;
            let snapshot = row.clone();
            match self.poll_pr(api.as_ref(), &repo, er, row, now).await {
                Ok(outcome) => report.prs.push((repo_id, pr, Ok(outcome))),
                Err(e) => {
                    self.record_error(snapshot, &e, now).await?;
                    report.prs.push((repo_id, pr, Err(e.to_string())));
                    if let CiError::RateLimited { reset_at } = e {
                        self.back_off_repo(repo_id, reset_at, now, report).await?;
                        return Ok(());
                    }
                }
            }
        }
        Ok(())
    }

    /// GitHub asked us to slow down: leave the whole repository alone until
    /// its reset time.
    pub(crate) async fn back_off_repo(
        &self,
        repo: RepositoryId,
        reset_at: Option<DateTime<Utc>>,
        now: DateTime<Utc>,
        report: &mut TickReport,
    ) -> CiResult<()> {
        let until = reset_at
            .filter(|t| *t > now)
            .unwrap_or_else(|| after(now, Duration::from_secs(900)));
        self.store.set_rate_limited(repo, Some(until)).await?;
        report.rate_limited.push(repo);
        Ok(())
    }

    /// Back off a PR whose poll failed: the interval doubles per consecutive
    /// error, up to `max_backoff`.
    async fn record_error(&self, mut row: PrRow, e: &CiError, now: DateTime<Utc>) -> CiResult<()> {
        tracing::warn!(pr = row.pr_number, error = %e, "CI watch poll failed");
        row.consecutive_errors = row.consecutive_errors.saturating_add(1);
        row.last_error = Some(truncate(&e.to_string(), 500));
        row.next_check_at = Some(after(now, self.config.backoff(row.consecutive_errors)));
        row.last_checked_at = Some(now);
        self.store.save_poll(&row, now).await
    }
}
