//! Git hosting providers.
//!
//! [`GitProvider`] is the only interface the rest of the system uses: issue
//! watching, pull-request modes and merge readiness are written against it, so
//! adding GitLab, Gitea, Forgejo or Bitbucket means adding one implementation
//! and one arm in [`ProviderFactory`] - no caller changes.
//!
//! Implemented today: **GitHub** ([`GitHubProvider`], github.com and GitHub
//! Enterprise Server via a configurable base URL) and **Forgejo**
//! ([`ForgejoProvider`], any instance by its address). The other
//! [`ProviderKind`] values exist so configuration can name them; asking the
//! factory for one returns `GitError::Unsupported`. There are no stubs
//! pretending to work.

mod forgejo;
pub(crate) mod github;
mod http;
pub(crate) mod json;
mod types;

pub use forgejo::{
    ForgejoProvider, NEEDED_SCOPES as FORGEJO_SCOPES, forgejo_api_base, forgejo_web_root,
    lacks_scope,
};
pub use github::{GitHubProvider, lacks_right};
pub use types::*;

use crate::accounts::GitAccount;
use crate::error::{GitError, GitResult};
use crate::service::{RightState, TokenRight};
use crate::token::TokenStore;
use async_trait::async_trait;
use std::sync::Arc;

/// Operations AmericanAI needs from a Git hosting service.
///
/// Pagination: list methods return a [`Page`] with an opaque `next` cursor to
/// pass back in the query. Errors are classified ([`GitError::Auth`],
/// `Forbidden`, `NotFound`, `Validation`, `RateLimited { reset_at, .. }`, …).
#[async_trait]
pub trait GitProvider: Send + Sync {
    fn kind(&self) -> ProviderKind;

    /// The account the credential belongs to. Used to verify a token.
    async fn authenticated_user(&self) -> GitResult<ProviderUser>;

    /// Repositories the account can access, including organisation and private ones.
    async fn list_repositories(&self, query: &RepoQuery) -> GitResult<Page<Repository>>;
    async fn get_repository(&self, repo: &RepoRef) -> GitResult<Repository>;

    /// Whether the token holds `right` on `repo`, found out without changing
    /// anything there. `Unknown` when the answer does not say.
    async fn probe_right(&self, _repo: &RepoRef, _right: TokenRight) -> GitResult<RightState> {
        Ok(RightState::Unknown)
    }

    /// Issues ordered by update time, oldest first. Pull requests are excluded
    /// unless `query.include_pull_requests`.
    async fn list_issues(&self, repo: &RepoRef, query: &IssueQuery) -> GitResult<IssueList>;
    async fn get_issue(&self, repo: &RepoRef, number: u64) -> GitResult<Issue>;
    async fn list_issue_comments(
        &self,
        repo: &RepoRef,
        number: u64,
        cursor: Option<&PageCursor>,
    ) -> GitResult<Page<IssueComment>>;
    /// Comment on an issue or pull request.
    async fn comment_on_issue(
        &self,
        repo: &RepoRef,
        number: u64,
        body: &str,
    ) -> GitResult<IssueComment>;
    /// Add labels; returns the full label set afterwards.
    async fn add_labels(
        &self,
        repo: &RepoRef,
        number: u64,
        labels: &[String],
    ) -> GitResult<Vec<String>>;
    /// Remove one label. Removing a label that is not present is not an error.
    async fn remove_label(&self, repo: &RepoRef, number: u64, label: &str) -> GitResult<()>;
    async fn assign(&self, repo: &RepoRef, number: u64, assignees: &[String]) -> GitResult<()>;

    async fn list_pull_requests(
        &self,
        repo: &RepoRef,
        query: &PullQuery,
    ) -> GitResult<Page<PullRequest>>;
    async fn get_pull_request(&self, repo: &RepoRef, number: u64) -> GitResult<PullRequest>;
    /// Create a pull request, then apply labels and request reviewers.
    async fn create_pull_request(
        &self,
        repo: &RepoRef,
        new: &NewPullRequest,
    ) -> GitResult<PullRequest>;
    /// Change the branch an open pull request targets (`base`). Used only
    /// for retargets the owner confirmed.
    async fn update_pull_request_base(
        &self,
        repo: &RepoRef,
        number: u64,
        base: &str,
    ) -> GitResult<PullRequest>;
    /// Commit statuses and check runs for a commit (normally a PR's head).
    async fn pull_request_checks(&self, repo: &RepoRef, head_sha: &str)
    -> GitResult<ChecksSummary>;
    /// All reviews, oldest first.
    async fn pull_request_reviews(&self, repo: &RepoRef, number: u64) -> GitResult<Vec<Review>>;
    /// Merge a pull request. The provider enforces its own protections; a
    /// refusal is `GitError::Conflict`.
    async fn merge_pull_request(
        &self,
        repo: &RepoRef,
        number: u64,
        request: &MergeRequest,
    ) -> GitResult<MergeResult>;

    async fn branch_protection(&self, repo: &RepoRef, branch: &str) -> GitResult<BranchProtection>;

    async fn list_releases(
        &self,
        repo: &RepoRef,
        cursor: Option<&PageCursor>,
    ) -> GitResult<Page<Release>>;
    async fn create_release(&self, repo: &RepoRef, new: &NewRelease) -> GitResult<Release>;

    async fn list_workflow_runs(
        &self,
        repo: &RepoRef,
        query: &WorkflowRunQuery,
    ) -> GitResult<Page<WorkflowRun>>;
}

/// Builds a provider client for a stored account. The seam lets the service
/// and the watcher be tested with a different provider, and is where future
/// providers are wired in.
pub trait ProviderFactory: Send + Sync {
    fn provider_for(&self, account: &GitAccount) -> GitResult<Arc<dyn GitProvider>>;

    /// A client for `account` that uses `token` instead of the stored one: to
    /// check a token before anything else can use it.
    fn provider_with(&self, account: &GitAccount, token: &str) -> GitResult<Arc<dyn GitProvider>>;
}

/// Reads the account's token from the [`TokenStore`] and builds the real client.
pub struct DefaultProviderFactory {
    tokens: Arc<dyn TokenStore>,
    http: reqwest::Client,
}

impl DefaultProviderFactory {
    pub fn new(tokens: Arc<dyn TokenStore>) -> GitResult<Self> {
        Ok(Self {
            tokens,
            http: http::client()?,
        })
    }
}

fn require_enabled(account: &GitAccount) -> GitResult<()> {
    if account.enabled {
        return Ok(());
    }
    Err(GitError::Forbidden(format!(
        "git account '{}' is disabled",
        account.display_name
    )))
}

impl ProviderFactory for DefaultProviderFactory {
    fn provider_for(&self, account: &GitAccount) -> GitResult<Arc<dyn GitProvider>> {
        require_enabled(account)?;
        let token = self.tokens.get(&account.token_ref())?.ok_or_else(|| {
            GitError::MissingCredential(format!(
                "no token stored for git account '{}'",
                account.display_name
            ))
        })?;
        self.provider_with(account, &token)
    }

    fn provider_with(&self, account: &GitAccount, token: &str) -> GitResult<Arc<dyn GitProvider>> {
        require_enabled(account)?;
        match account.provider {
            ProviderKind::GitHub => {
                let base = account
                    .base_url
                    .clone()
                    .unwrap_or_else(|| "https://api.github.com".to_string());
                Ok(Arc::new(GitHubProvider::with_client(
                    self.http.clone(),
                    &base,
                    token,
                )?))
            }
            ProviderKind::Forgejo => {
                // Self-hosted only: there is no default address to fall back to.
                let base = account.base_url.as_deref().ok_or_else(|| {
                    GitError::invalid(format!(
                        "git account '{}' has no Forgejo address",
                        account.display_name
                    ))
                })?;
                Ok(Arc::new(ForgejoProvider::with_client(
                    self.http.clone(),
                    base,
                    token,
                )?))
            }
            other => Err(GitError::Unsupported(format!(
                "{other:?} is not implemented yet; only GitHub and Forgejo are"
            ))),
        }
    }
}
