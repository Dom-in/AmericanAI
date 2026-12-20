//! Reading a tracked pull request's state from the hosting service.

use super::GitService;
use crate::error::{GitError, GitResult};
use crate::ids::TraceId;
use crate::pr::{TracePrState, TraceRecord};
use crate::provider::{PullQuery, PullRequest, PullState, StateFilter};
use chrono::Duration;

/// A pull request a person opened for a prepared branch may look slightly
/// older than the branch's record when this PC's clock runs ahead.
const CLOCK_SKEW: Duration = Duration::minutes(10);

impl GitService {
    /// Ask the hosting service what became of a tracked pull request and
    /// record the answer. In manual mode the pull request is opened by a
    /// person: it is looked up by its branch, newest first. Read-only on the
    /// hosting service. Returns the record as stored afterwards.
    pub async fn refresh_pull_request_state(&self, id: TraceId) -> GitResult<TraceRecord> {
        let gone = || GitError::not_found("tracked branch", id);
        let trace = self.trace.get(id).await?.ok_or_else(gone)?;
        let repo = self.get_repository(trace.repository_id).await?;
        let provider = self.provider(&repo).await?;
        let mut found: Option<PullRequest> = None;
        if trace.pr_state == Some(TracePrState::DraftPrepared) {
            let query = PullQuery {
                state: StateFilter::All,
                head: Some(trace.branch.clone()),
                per_page: Some(30),
                ..PullQuery::default()
            };
            found = provider
                .list_pull_requests(&repo.repo_ref(), &query)
                .await?
                .items
                .into_iter()
                // The branch name may have been used before for other work.
                .filter(|p| {
                    p.head_ref == trace.branch && p.created_at + CLOCK_SKEW >= trace.created_at
                })
                .max_by_key(|p| p.number);
        }
        if found.is_none()
            && let Some(number) = trace.pr_number
        {
            found = Some(provider.get_pull_request(&repo.repo_ref(), number).await?);
        }
        let Some(pr) = found else {
            return Ok(trace);
        };
        let state = match pr.state {
            PullState::Open => TracePrState::Open,
            PullState::Merged => TracePrState::Merged,
            PullState::Closed => TracePrState::Closed,
        };
        self.trace
            .set_pull_request(
                repo.id,
                &trace.branch,
                Some(pr.number),
                Some(&pr.html_url),
                state,
            )
            .await?;
        if state == TracePrState::Merged {
            self.trace
                .mark_merged(
                    repo.id,
                    pr.number,
                    pr.merge_commit_sha.as_deref(),
                    pr.merged_at.unwrap_or_else(aai_core::now),
                )
                .await?;
        }
        self.trace.get(id).await?.ok_or_else(gone)
    }
}
