//! Checking the review comments of due pull requests: the second half of
//! [`CiWatcher::tick`].

use super::model::{CommentOutcome, PrCommentStatus};
use super::parse::{ReviewComment, Reviews, fetch_list, parse_inline, parse_reviews};
use super::text::{CommentAlert, CommentTaskRequest, batch_len};
use crate::api::{Fetched, GitHubApi, Host, repo_path};
use crate::classify::parse_pull;
use crate::error::{CiError, CiResult, truncate};
use crate::forgejo;
use crate::store::{Claim, CommentRepo, CommentRow};
use crate::watcher::{CiWatcher, TickReport, after};
use aai_git::{RepoRef, RepositoryId};
use chrono::{DateTime, Utc};

impl CiWatcher {
    /// Where comment checking stands on each open PR of a repository.
    pub async fn comment_status(&self, repo: RepositoryId) -> CiResult<Vec<PrCommentStatus>> {
        self.store.comment_status(repo).await
    }

    pub(crate) async fn tick_comments(
        &self,
        now: DateTime<Utc>,
        report: &mut TickReport,
    ) -> CiResult<()> {
        let mut budget = self.config.max_prs_per_tick;
        for cr in self.store.comment_repos().await? {
            if budget == 0 {
                break;
            }
            if self.gate.emergency_stopped() {
                report.stopped = true;
                break;
            }
            let id = cr.repository_id;
            if report.rate_limited.contains(&id) {
                continue;
            }
            if cr.rate_limited_until.is_some_and(|t| t > now) {
                report.rate_limited.push(id);
                continue;
            }
            match self.selection.selected(id).await {
                Ok(true) => {}
                Ok(false) => continue,
                Err(e) => {
                    report.errors.push((id, e.to_string()));
                    continue;
                }
            }
            if let Err(e) = self.tick_comment_repo(&cr, now, &mut budget, report).await {
                tracing::warn!(repository = %id, error = %e, "review comments could not be checked");
                report.errors.push((id, e.to_string()));
            }
        }
        Ok(())
    }

    async fn tick_comment_repo(
        &self,
        cr: &CommentRepo,
        now: DateTime<Utc>,
        budget: &mut usize,
        report: &mut TickReport,
    ) -> CiResult<()> {
        let repo_id = cr.repository_id;
        self.store.discover(repo_id, now).await?;
        let due = self.store.comments_due(repo_id, now, *budget).await?;
        if due.is_empty() {
            return Ok(());
        }
        let (repo, api) = self.clients.watch_client_for(repo_id).await?;
        for mut row in due {
            if self.gate.emergency_stopped() {
                report.stopped = true;
                return Ok(());
            }
            *budget = budget.saturating_sub(1);
            let pr = row.pr_number;
            match self
                .poll_comments(api.as_ref(), &repo, cr, &mut row, now)
                .await
            {
                Ok(outcome) => report.comments.push((repo_id, pr, Ok(outcome))),
                Err(e) => {
                    let errors = row.consecutive_errors.saturating_add(1);
                    let retry = after(now, self.config.backoff(errors));
                    let message = truncate(&e.to_string(), 500);
                    self.store
                        .comment_poll_failed(&row, errors, &message, retry, now)
                        .await?;
                    report.comments.push((repo_id, pr, Err(message)));
                    if let CiError::RateLimited { reset_at } = e {
                        self.back_off_repo(repo_id, reset_at, now, report).await?;
                        return Ok(());
                    }
                }
            }
        }
        Ok(())
    }

    async fn poll_comments(
        &self,
        api: &dyn GitHubApi,
        repo: &RepoRef,
        cr: &CommentRepo,
        row: &mut CommentRow,
        now: DateTime<Utc>,
    ) -> CiResult<CommentOutcome> {
        let (repo_id, pr) = (cr.repository_id, row.pr_number);
        let base = format!("{}/pulls/{pr}", repo_path(repo));
        if let Fetched::Fresh { json, etag } = api.get_json(&base, row.pr_etag.as_deref()).await? {
            let (open, _) = parse_pull(&json)?;
            if !open {
                self.store.close_pr(repo_id, pr, now).await?;
                return Ok(CommentOutcome::Closed);
            }
            row.pr_etag = etag;
        }
        // A claim left without a task: the app ended while creating it.
        self.store.release_unfinished(repo_id, pr).await?;

        let (found, drafts, etags) = match api.host() {
            Host::GitHub => {
                let mut found: Vec<ReviewComment> = Vec::new();
                let mut drafts = Vec::new();
                let mut etags = (row.reviews_etag.clone(), row.comments_etag.clone());
                let path = format!("{base}/reviews");
                if let Some((items, etag)) =
                    fetch_list(api, &path, row.reviews_etag.as_deref()).await?
                {
                    let reviews = parse_reviews(&items)?;
                    self.record_approvals(cr, pr, &reviews, now).await?;
                    found.extend(reviews.comments);
                    drafts = reviews.drafts;
                    etags.0 = etag;
                }
                let path = format!("{base}/comments");
                if let Some((items, etag)) =
                    fetch_list(api, &path, row.comments_etag.as_deref()).await?
                {
                    found.extend(parse_inline(&items)?);
                    etags.1 = etag;
                }
                (found, drafts, etags)
            }
            Host::Forgejo => {
                // Comments can join a review that was submitted earlier, so
                // the lists are read whole every time; no ETag is kept.
                let items = forgejo::read_reviews(api, &base).await?;
                let (reviews, with_comments) = forgejo::parse_reviews(&items)?;
                if with_comments.len() > forgejo::MAX_REVIEWS_WITH_COMMENTS {
                    return Err(CiError::Decode(format!(
                        "the pull request has more than {} reviews with comments; they are not read",
                        forgejo::MAX_REVIEWS_WITH_COMMENTS
                    )));
                }
                self.record_approvals(cr, pr, &reviews, now).await?;
                let mut found = reviews.comments;
                for review in with_comments {
                    found.extend(forgejo::read_review_comments(api, &base, review).await?);
                }
                (found, reviews.drafts, (None, None))
            }
        };
        let handled = self.store.handled(repo_id, pr).await?;
        let mut new: Vec<ReviewComment> = found
            .into_iter()
            .filter(|c| cr.reviewers.allows(c.author_id, c.created_at))
            .filter(|c| !handled.contains(&(c.kind.as_str().to_string(), c.id)))
            .filter(|c| !c.review_id.is_some_and(|r| drafts.contains(&r)))
            .collect();
        new.sort_by_key(|c| (c.created_at, c.id));

        // Anything not handled now must be read again, so its ETags are not
        // kept: a 304 later on would hide it.
        let mut all_handled = drafts.is_empty();
        let outcome = if new.is_empty() {
            CommentOutcome::Nothing
        } else if let Some(reason) = self.hold(row, &new, now).await? {
            all_handled = false;
            CommentOutcome::Waiting(reason)
        } else {
            let batch = batch_len(&new);
            all_handled &= batch == new.len();
            self.file_comments(repo, cr, row, &new[..batch], api.host(), now)
                .await?
        };
        (row.reviews_etag, row.comments_etag) = if all_handled { etags } else { (None, None) };
        row.next_check_at = Some(after(now, self.config.pending_interval));
        self.store.save_comment_poll(row, now).await?;
        Ok(outcome)
    }

    /// Approvals by listed reviewers start the count of tasks again.
    async fn record_approvals(
        &self,
        cr: &CommentRepo,
        pr: u64,
        reviews: &Reviews,
        now: DateTime<Utc>,
    ) -> CiResult<()> {
        for a in &reviews.approvals {
            if cr.reviewers.allows(a.author_id, a.at) {
                self.store
                    .record_approval(cr.repository_id, pr, a.id, now)
                    .await?;
            }
        }
        Ok(())
    }

    /// Why new comments are not filed yet, if so.
    async fn hold(
        &self,
        row: &CommentRow,
        new: &[ReviewComment],
        now: DateTime<Utc>,
    ) -> CiResult<Option<String>> {
        if self.gate.emergency_stopped() {
            return Ok(Some("the emergency stop is engaged".into()));
        }
        if self.gate.employee_paused(row.employee_id).await? {
            return Ok(Some("the employee who owns the PR is paused".into()));
        }
        // The single comments of one review arrive one by one: let them
        // settle, but not for longer than `comment_max_wait`.
        let (oldest, newest) = match new {
            [] => return Ok(None),
            [first, .., last] => (first.created_at, last.created_at),
            [only] => (only.created_at, only.created_at),
        };
        if after(newest, self.config.comment_settle) > now
            && after(oldest, self.config.comment_max_wait) > now
        {
            return Ok(Some("the reviewer may still be writing".into()));
        }
        let last = self
            .store
            .latest_comment_task(row.repository_id, row.pr_number)
            .await?;
        if let Some(task) = last
            && self.sink.task_underway(task).await?
        {
            return Ok(Some("the last fix task is not done yet".into()));
        }
        Ok(None)
    }

    async fn file_comments(
        &self,
        repo: &RepoRef,
        cr: &CommentRepo,
        row: &CommentRow,
        comments: &[ReviewComment],
        host: Host,
        now: DateTime<Utc>,
    ) -> CiResult<CommentOutcome> {
        let (repo_id, pr) = (cr.repository_id, row.pr_number);
        let claim = self
            .store
            .claim_comments(repo_id, pr, cr.max_fix_tasks, comments, now)
            .await?;
        let done = match claim {
            Claim::Task { attempt } => {
                let request = CommentTaskRequest {
                    repository_id: repo_id,
                    repo: repo.clone(),
                    pr_number: pr,
                    employee_id: row.employee_id,
                    source_task_id: row.source_task_id,
                    attempt,
                    max_attempts: cr.max_fix_tasks,
                    comments: comments.to_vec(),
                    host,
                };
                match self.sink.create_comment_task(&request).await {
                    Ok(task) => {
                        self.store
                            .attach_comment_task(repo_id, pr, comments, task)
                            .await?;
                        Ok(CommentOutcome::TaskCreated {
                            task,
                            attempt,
                            comments: comments.len(),
                        })
                    }
                    Err(e) => Err(e),
                }
            }
            Claim::NotifyOwner => {
                let alert = CommentAlert {
                    repository_id: repo_id,
                    repo: repo.clone(),
                    pr_number: pr,
                    employee_id: row.employee_id,
                    attempts: cr.max_fix_tasks,
                    last_task: self.store.latest_comment_task(repo_id, pr).await?,
                    comments: comments.len(),
                    newest_comment: comments.last().map_or(0, |c| c.id),
                };
                self.notifier
                    .comment_tasks_exhausted(&alert)
                    .await
                    .map(|()| CommentOutcome::OwnerNotified)
            }
            Claim::Suppressed | Claim::AlreadyHandled => Ok(CommentOutcome::Suppressed),
        };
        if done.is_err() {
            self.store
                .release_comments(repo_id, pr, comments, claim)
                .await?;
        }
        done
    }
}
