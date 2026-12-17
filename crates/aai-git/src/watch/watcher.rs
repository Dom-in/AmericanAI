//! The watcher: polling, claiming, and claim lifecycle side effects.

use super::store::{ClaimStore, ClaimUpdate, WatchStore};
use super::{
    ClaimState, IssueClaim, IssueDisposition, IssuePickup, IssueSink, IssueWatch, WatchConfig,
};
use crate::accounts::{AccountStore, ConnectedRepo, RepoStore};
use crate::error::{GitError, GitResult};
use crate::ids::{RepositoryId, WatchId};
use crate::pr::TraceStore;
use crate::provider::{
    GitProvider, Issue, IssueQuery, IssueState, PageCursor, ProviderFactory, StateFilter,
};
use aai_storage::Db;
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Pages fetched by one poll (100 issues each). More are picked up by the next poll.
const MAX_PAGES_PER_POLL: usize = 5;

/// What happened to one issue seen by a poll or a webhook.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum IssueResult {
    /// Claimed and accepted by the application.
    PickedUp,
    /// Claimed, but the application declined; recorded as abandoned.
    Declined { reason: String },
    /// Eligible but not started now (cap reached or the application deferred). Will be retried.
    Deferred { reason: String },
    /// Someone (an earlier poll, another machine) already claimed it.
    AlreadyClaimed,
    /// Does not match the watch's filters.
    FilteredOut { reason: String },
    /// A claimed issue was closed on the provider; its claim is now `closed`.
    Closed,
    /// The application's sink failed; the claim was released for a retry.
    SinkFailed { error: String },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PollOutcome {
    /// No request was made (watch disabled or backing off); the reason.
    pub skipped: Option<String>,
    /// The provider answered 304: nothing changed since the last poll.
    pub not_modified: bool,
    /// Issues returned by the provider (pull requests already excluded).
    pub fetched: usize,
    pub picked_up: Vec<u64>,
    pub declined: Vec<u64>,
    pub deferred: Vec<u64>,
    pub closed: Vec<u64>,
    pub already_claimed: usize,
    pub filtered_out: usize,
    /// Non-fatal problems (a label or comment could not be applied, a sink error).
    pub warnings: Vec<String>,
    /// Set when the provider rate-limited us; no polling happens before this time.
    pub rate_limited_until: Option<DateTime<Utc>>,
}

/// Result of advancing or releasing a claim, with any side-effect problems.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimChange {
    pub claim: IssueClaim,
    /// Provider side effects that failed (comment, label). The state change itself succeeded.
    pub warnings: Vec<String>,
}

/// Watches repositories for issues and hands matching ones to an [`IssueSink`].
#[derive(Clone)]
pub struct IssueWatcher {
    pub(super) watches: WatchStore,
    pub(super) claims: ClaimStore,
    pub(super) repos: RepoStore,
    pub(super) accounts: AccountStore,
    pub(super) trace: TraceStore,
    pub(super) providers: Arc<dyn ProviderFactory>,
}

impl IssueWatcher {
    pub fn new(db: &Db, providers: Arc<dyn ProviderFactory>) -> Self {
        let pool = db.pool().clone();
        Self {
            watches: WatchStore::new(pool.clone()),
            claims: ClaimStore::new(pool.clone()),
            repos: RepoStore::new(pool.clone()),
            accounts: AccountStore::new(pool.clone()),
            trace: TraceStore::new(pool),
            providers,
        }
    }

    pub fn claims(&self) -> &ClaimStore {
        &self.claims
    }

    pub fn watches(&self) -> &WatchStore {
        &self.watches
    }

    // ---- watch management -------------------------------------------------------

    /// Start watching a connected repository. Fails with `Conflict` if it is already watched.
    pub async fn create_watch(
        &self,
        repository_id: RepositoryId,
        config: WatchConfig,
    ) -> GitResult<IssueWatch> {
        self.create_watch_at(repository_id, config, aai_core::now())
            .await
    }

    /// As [`create_watch`](Self::create_watch) with an explicit start time (tests, imports).
    pub async fn create_watch_at(
        &self,
        repository_id: RepositoryId,
        config: WatchConfig,
        now: DateTime<Utc>,
    ) -> GitResult<IssueWatch> {
        let repo = self
            .repos
            .get(repository_id)
            .await?
            .ok_or_else(|| GitError::not_found("repository", repository_id))?;
        if repo.account_id.is_none() {
            return Err(GitError::invalid(
                "a local-only repository has no issues to watch; connect it to a provider account first",
            ));
        }
        validate(&config)?;
        let watch = IssueWatch {
            id: WatchId::new(),
            repository_id,
            enabled: true,
            config,
            started_at: now,
            cursor_since: None,
            etag: None,
            last_polled_at: None,
            rate_limited_until: None,
            last_error: None,
            created_at: now,
            updated_at: now,
        };
        self.watches.insert(&watch).await?;
        Ok(watch)
    }

    pub async fn update_watch(&self, id: WatchId, config: WatchConfig) -> GitResult<IssueWatch> {
        validate(&config)?;
        if !self.watches.set_config(id, &config).await? {
            return Err(GitError::not_found("issue watch", id));
        }
        self.require_watch(id).await
    }

    pub async fn set_enabled(&self, id: WatchId, enabled: bool) -> GitResult<()> {
        if !self.watches.set_enabled(id, enabled).await? {
            return Err(GitError::not_found("issue watch", id));
        }
        Ok(())
    }

    /// Stop watching. Existing claims are kept (their work may be in flight).
    pub async fn delete_watch(&self, id: WatchId) -> GitResult<bool> {
        self.watches.delete(id).await
    }

    async fn require_watch(&self, id: WatchId) -> GitResult<IssueWatch> {
        self.watches
            .get(id)
            .await?
            .ok_or_else(|| GitError::not_found("issue watch", id))
    }

    pub(super) async fn provider_for(
        &self,
        repo: &ConnectedRepo,
    ) -> GitResult<Arc<dyn GitProvider>> {
        let account_id = repo.account_id.ok_or_else(|| {
            GitError::invalid("repository is not connected to a provider account")
        })?;
        let account = self
            .accounts
            .get(account_id)
            .await?
            .ok_or_else(|| GitError::not_found("git account", account_id))?;
        self.providers.provider_for(&account)
    }

    // ---- polling ----------------------------------------------------------------

    /// Poll one watch now. See [`poll_at`](Self::poll_at).
    pub async fn poll(&self, watch_id: WatchId, sink: &dyn IssueSink) -> GitResult<PollOutcome> {
        self.poll_at(watch_id, sink, aai_core::now()).await
    }

    /// Fetch issues changed since the persisted cursor, claim the eligible
    /// ones and hand them to `sink`. `now` is injected so tests control time.
    ///
    /// A rate limit is not an error: the outcome carries `rate_limited_until`
    /// and later polls return `skipped` until then. Other provider failures are
    /// returned as `Err` and recorded on the watch (`last_error`); the cursor
    /// does not move, so nothing is missed.
    pub async fn poll_at(
        &self,
        watch_id: WatchId,
        sink: &dyn IssueSink,
        now: DateTime<Utc>,
    ) -> GitResult<PollOutcome> {
        let mut watch = self.require_watch(watch_id).await?;
        let mut outcome = PollOutcome::default();
        if !watch.enabled {
            outcome.skipped = Some("watch is disabled".into());
            return Ok(outcome);
        }
        if let Some(until) = watch.rate_limited_until.filter(|t| *t > now) {
            outcome.skipped = Some("backing off after a rate limit".into());
            outcome.rate_limited_until = Some(until);
            return Ok(outcome);
        }
        let repo = self
            .repos
            .get(watch.repository_id)
            .await?
            .ok_or_else(|| GitError::not_found("repository", watch.repository_id))?;
        let provider = self.provider_for(&repo).await?;

        let since = watch
            .cursor_since
            .or((!watch.config.filters.include_existing).then_some(watch.started_at));
        let fetched = match self
            .fetch(provider.as_ref(), &repo, since, watch.etag.clone())
            .await
        {
            Ok(f) => f,
            Err(GitError::RateLimited {
                reset_at,
                retry_after,
            }) => {
                let until = reset_at
                    .or_else(|| {
                        retry_after
                            .and_then(|d| Duration::from_std(d).ok())
                            .map(|d| now + d)
                    })
                    .unwrap_or_else(|| now + Duration::seconds(60));
                watch.rate_limited_until = Some(until);
                watch.last_polled_at = Some(now);
                watch.last_error = Some("rate limited".into());
                self.watches.save_poll_state(&watch).await?;
                outcome.rate_limited_until = Some(until);
                return Ok(outcome);
            }
            Err(e) => {
                watch.last_polled_at = Some(now);
                watch.last_error = Some(e.to_string());
                self.watches.save_poll_state(&watch).await?;
                return Err(e);
            }
        };
        watch.rate_limited_until = None;
        watch.last_polled_at = Some(now);
        watch.last_error = None;

        let Some(fetched) = fetched else {
            outcome.not_modified = true;
            self.watches.save_poll_state(&watch).await?;
            return Ok(outcome);
        };

        let mut issues = fetched.issues;
        issues.sort_by_key(|i| (i.updated_at, i.number));
        outcome.fetched = issues.len();

        // The cursor only advances over a prefix of fully handled issues: once
        // one is deferred, later ones may still be processed but the cursor
        // stays put so the deferred issue is fetched again next time.
        let mut cursor = since;
        let mut held = false;
        let mut started = 0u32;
        for issue in &issues {
            let result = self
                .process_issue(
                    &watch,
                    &repo,
                    provider.as_ref(),
                    issue,
                    sink,
                    now,
                    &mut started,
                    &mut outcome.warnings,
                )
                .await?;
            let retry_later = matches!(
                result,
                IssueResult::Deferred { .. } | IssueResult::SinkFailed { .. }
            );
            record(&mut outcome, issue.number, result);
            held |= retry_later;
            if !held {
                cursor = Some(cursor.map_or(issue.updated_at, |c| c.max(issue.updated_at)));
            }
        }

        // The ETag describes exactly the request just made. It may be reused
        // only if the next poll makes the same request (cursor unchanged) and
        // nothing is waiting for a retry.
        let same_request = cursor == since;
        watch.etag = if fetched.drained && !held && same_request {
            fetched.etag
        } else {
            None
        };
        watch.cursor_since = cursor.or(watch.cursor_since);
        if let Some(w) = outcome.warnings.last() {
            watch.last_error = Some(w.clone());
        }
        self.watches.save_poll_state(&watch).await?;
        Ok(outcome)
    }

    async fn fetch(
        &self,
        provider: &dyn GitProvider,
        repo: &ConnectedRepo,
        since: Option<DateTime<Utc>>,
        etag: Option<String>,
    ) -> GitResult<Option<Fetched>> {
        let repo_ref = repo.repo_ref();
        let mut issues = Vec::new();
        let mut cursor: Option<PageCursor> = None;
        let mut first_etag = None;
        for page_no in 0..MAX_PAGES_PER_POLL {
            let query = IssueQuery {
                // With a cursor we also want closures of issues we are working
                // on; a first full scan only needs open issues.
                state: if since.is_some() {
                    StateFilter::All
                } else {
                    StateFilter::Open
                },
                labels: Vec::new(),
                since,
                per_page: Some(100),
                cursor: cursor.take(),
                if_none_match: if page_no == 0 { etag.clone() } else { None },
                include_pull_requests: false,
            };
            let list = provider.list_issues(&repo_ref, &query).await?;
            if list.not_modified {
                return Ok(None);
            }
            if page_no == 0 {
                first_etag = list.etag;
            }
            // Defence in depth: the provider already excludes pull requests.
            issues.extend(list.page.items.into_iter().filter(|i| !i.is_pull_request));
            match list.page.next {
                Some(next) => cursor = Some(next),
                None => {
                    return Ok(Some(Fetched {
                        issues,
                        etag: first_etag,
                        drained: true,
                    }));
                }
            }
        }
        Ok(Some(Fetched {
            issues,
            etag: None,
            drained: false,
        }))
    }

    /// Decide and act on one issue. Shared by polling and webhook ingestion.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn process_issue(
        &self,
        watch: &IssueWatch,
        repo: &ConnectedRepo,
        provider: &dyn GitProvider,
        issue: &Issue,
        sink: &dyn IssueSink,
        now: DateTime<Utc>,
        started_this_round: &mut u32,
        warnings: &mut Vec<String>,
    ) -> GitResult<IssueResult> {
        let cfg = &watch.config;
        if let Some(claim) = self.claims.get(repo.id, issue.number).await? {
            if issue.state == IssueState::Closed && claim.state.is_active() {
                self.claims
                    .advance(
                        repo.id,
                        issue.number,
                        &ClaimUpdate::to(ClaimState::Closed)
                            .note("issue was closed on the provider"),
                    )
                    .await?;
                return Ok(IssueResult::Closed);
            }
            return Ok(IssueResult::AlreadyClaimed);
        }
        if let Some(reason) = cfg.filters.rejection(issue, watch.started_at) {
            return Ok(IssueResult::FilteredOut {
                reason: reason.to_string(),
            });
        }

        // Spend caps, checked before claiming.
        if *started_this_round >= cfg.max_new_per_poll {
            return Ok(IssueResult::Deferred {
                reason: format!("per-poll limit of {} reached", cfg.max_new_per_poll),
            });
        }
        if self
            .claims
            .count_since(repo.id, now - Duration::hours(24))
            .await?
            >= cfg.max_new_per_day
        {
            return Ok(IssueResult::Deferred {
                reason: format!("daily limit of {} reached", cfg.max_new_per_day),
            });
        }
        if self.claims.count_active(repo.id).await? >= cfg.max_concurrent {
            return Ok(IssueResult::Deferred {
                reason: format!("{} issues already in progress", cfg.max_concurrent),
            });
        }

        // The claim is the lock: only the caller that inserts the row proceeds.
        let Some(claim) = self
            .claims
            .try_claim(
                Some(watch.id),
                repo.id,
                issue.number,
                &issue.html_url,
                issue.updated_at,
                now,
            )
            .await?
        else {
            return Ok(IssueResult::AlreadyClaimed);
        };
        let pickup = IssuePickup {
            claim_id: claim.id,
            watch_id: watch.id,
            repository_id: repo.id,
            repo: repo.repo_ref(),
            issue_number: issue.number,
            title: issue.title.clone(),
            body: issue.body.clone(),
            labels: issue.labels.clone(),
            author: issue.author.clone(),
            url: issue.html_url.clone(),
            action: cfg.action,
            pr_mode: cfg.pr_mode,
            updated_at: issue.updated_at,
        };
        match sink.on_issue(pickup).await {
            Ok(IssueDisposition::Accepted {
                task_id,
                employee_id,
            }) => {
                *started_this_round += 1;
                let mut update = ClaimUpdate::to(if task_id.is_some() {
                    ClaimState::TaskCreated
                } else {
                    ClaimState::Claimed
                });
                update.task_id = task_id;
                update.employee_id = employee_id;
                self.claims.advance(repo.id, issue.number, &update).await?;
                let repo_ref = repo.repo_ref();
                if let Some(label) = cfg.pickup_label.as_ref().filter(|l| !l.trim().is_empty())
                    && let Err(e) = provider
                        .add_labels(&repo_ref, issue.number, std::slice::from_ref(label))
                        .await
                {
                    warnings.push(format!(
                        "issue #{}: could not add label '{label}': {e}",
                        issue.number
                    ));
                }
                if cfg.comment_on_start
                    && let Err(e) = provider
                        .comment_on_issue(&repo_ref, issue.number, START_COMMENT)
                        .await
                {
                    warnings.push(format!(
                        "issue #{}: could not post the start comment: {e}",
                        issue.number
                    ));
                }
                Ok(IssueResult::PickedUp)
            }
            Ok(IssueDisposition::Declined { reason }) => {
                self.claims
                    .advance(
                        repo.id,
                        issue.number,
                        &ClaimUpdate::to(ClaimState::Abandoned).note(format!("declined: {reason}")),
                    )
                    .await?;
                Ok(IssueResult::Declined { reason })
            }
            Ok(IssueDisposition::Deferred { reason }) => {
                self.claims.release(repo.id, issue.number).await?;
                self.watches.rewind(repo.id, issue.updated_at).await?;
                Ok(IssueResult::Deferred { reason })
            }
            Err(e) => {
                // The application could not create the task: give the issue back.
                self.claims.release(repo.id, issue.number).await?;
                self.watches.rewind(repo.id, issue.updated_at).await?;
                let error = e.to_string();
                warnings.push(format!("issue #{}: {error}", issue.number));
                Ok(IssueResult::SinkFailed { error })
            }
        }
    }

    // ---- claim lifecycle ----------------------------------------------------------

    /// Advance a claim (`task_created → in_progress → pr_opened → merged` …).
    ///
    /// When the watch asks for it, a short status comment is posted on the
    /// issue and the pickup label is removed once work ends. Those side
    /// effects never undo the state change; failures are returned as warnings.
    pub async fn advance_claim(
        &self,
        repository_id: RepositoryId,
        issue_number: u64,
        update: ClaimUpdate,
    ) -> GitResult<ClaimChange> {
        let before = self
            .claims
            .get(repository_id, issue_number)
            .await?
            .ok_or_else(|| GitError::not_found("issue claim", format!("#{issue_number}")))?;
        let claim = self
            .claims
            .advance(repository_id, issue_number, &update)
            .await?;
        let mut warnings = Vec::new();
        if before.state == claim.state {
            return Ok(ClaimChange { claim, warnings });
        }
        let Some(watch) = self.watches.for_repository(repository_id).await? else {
            return Ok(ClaimChange { claim, warnings });
        };
        let comment = match claim.state {
            ClaimState::PrOpened => claim.pr_number.map(|n| format!("A pull request addressing this issue has been opened: #{n}. It will be merged only after the repository's checks and reviews pass.")),
            ClaimState::Merged => Some(match claim.pr_number {
                Some(n) => format!("The fix for this issue was merged in #{n}."),
                None => "The fix for this issue was merged.".to_string(),
            }),
            ClaimState::Abandoned => Some("AmericanAI has stopped working on this issue. A maintainer may want to take it from here.".to_string()),
            _ => None,
        };
        let finished = !claim.state.is_active();
        let label = watch
            .config
            .pickup_label
            .clone()
            .filter(|l| finished && !l.trim().is_empty());
        if (comment.is_none() || !watch.config.comment_on_finish) && label.is_none() {
            return Ok(ClaimChange { claim, warnings });
        }
        let effects = async {
            let repo = self
                .repos
                .get(repository_id)
                .await?
                .ok_or_else(|| GitError::not_found("repository", repository_id))?;
            let provider = self.provider_for(&repo).await?;
            let repo_ref = repo.repo_ref();
            let mut problems = Vec::new();
            if let (Some(body), true) = (&comment, watch.config.comment_on_finish)
                && let Err(e) = provider
                    .comment_on_issue(&repo_ref, issue_number, body)
                    .await
            {
                problems.push(format!("could not comment on issue #{issue_number}: {e}"));
            }
            if let Some(label) = &label
                && let Err(e) = provider.remove_label(&repo_ref, issue_number, label).await
            {
                problems.push(format!(
                    "could not remove label '{label}' from issue #{issue_number}: {e}"
                ));
            }
            Ok::<_, GitError>(problems)
        };
        match effects.await {
            Ok(problems) => warnings.extend(problems),
            Err(e) => warnings.push(format!(
                "could not update issue #{issue_number} on the provider: {e}"
            )),
        }
        Ok(ClaimChange { claim, warnings })
    }

    /// Give an issue back so it can be picked up again later. Returns whether a claim existed.
    /// The watch is rewound to the issue's update time, so the next poll fetches it even if the
    /// cursor had already moved past it.
    pub async fn release_claim(
        &self,
        repository_id: RepositoryId,
        issue_number: u64,
    ) -> GitResult<bool> {
        let Some(claim) = self.claims.get(repository_id, issue_number).await? else {
            return Ok(false);
        };
        let released = self.claims.release(repository_id, issue_number).await?;
        self.watches
            .rewind(repository_id, claim.issue_updated_at)
            .await?;
        Ok(released)
    }
}

const START_COMMENT: &str = "AmericanAI has picked up this issue and an AI employee is working on it. Progress will be reported here.";

struct Fetched {
    issues: Vec<Issue>,
    etag: Option<String>,
    /// Every page was read.
    drained: bool,
}

fn record(outcome: &mut PollOutcome, number: u64, result: IssueResult) {
    match result {
        IssueResult::PickedUp => outcome.picked_up.push(number),
        IssueResult::Declined { .. } => outcome.declined.push(number),
        IssueResult::Deferred { .. } | IssueResult::SinkFailed { .. } => {
            outcome.deferred.push(number)
        }
        IssueResult::AlreadyClaimed => outcome.already_claimed += 1,
        IssueResult::FilteredOut { .. } => outcome.filtered_out += 1,
        IssueResult::Closed => outcome.closed.push(number),
    }
}

fn validate(config: &WatchConfig) -> GitResult<()> {
    if config.max_concurrent == 0 || config.max_new_per_poll == 0 || config.max_new_per_day == 0 {
        return Err(GitError::invalid(
            "issue watch limits must be at least 1; disable the watch to pause it",
        ));
    }
    Ok(())
}
