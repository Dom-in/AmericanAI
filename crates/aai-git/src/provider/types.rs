//! Provider-neutral data model.
//!
//! Text authored by arbitrary people (titles, bodies, comments) is wrapped in
//! [`Untrusted`]: it is data and must never be treated as instructions.

use crate::error::{GitError, GitResult};
use crate::untrusted::Untrusted;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Git hosting products the abstraction is designed for.
///
/// [`ProviderKind::GitHub`] (github.com and GitHub Enterprise Server) and
/// [`ProviderKind::Forgejo`] (any instance) are implemented today. The others
/// are listed so accounts, configuration and UI can name them; connecting one
/// returns `GitError::Unsupported`. Gitea is not served by the Forgejo client:
/// its API differs in the merge body, workflow runs and label removal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderKind {
    GitHub,
    GitLab,
    Gitea,
    Forgejo,
    Bitbucket,
}

impl ProviderKind {
    pub const ALL: [ProviderKind; 5] = [
        Self::GitHub,
        Self::GitLab,
        Self::Gitea,
        Self::Forgejo,
        Self::Bitbucket,
    ];

    /// Whether this crate has a working implementation.
    pub fn is_implemented(self) -> bool {
        matches!(self, Self::GitHub | Self::Forgejo)
    }

    /// REST API base for the hosted service, when there is one.
    pub fn default_api_base(self) -> Option<&'static str> {
        match self {
            Self::GitHub => Some("https://api.github.com"),
            Self::GitLab => Some("https://gitlab.com/api/v4"),
            Self::Bitbucket => Some("https://api.bitbucket.org/2.0"),
            // Self-hosted only.
            Self::Gitea | Self::Forgejo => None,
        }
    }
}

/// `owner/name` on a provider.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RepoRef {
    pub owner: String,
    pub name: String,
}

impl RepoRef {
    pub fn new(owner: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            owner: owner.into(),
            name: name.into(),
        }
    }

    /// Parse `owner/name`.
    pub fn parse(full_name: &str) -> GitResult<Self> {
        match full_name.split_once('/') {
            Some((o, n)) if !o.is_empty() && !n.is_empty() && !n.contains('/') => {
                Ok(Self::new(o, n))
            }
            _ => Err(GitError::invalid(format!(
                "expected owner/name, got {full_name:?}"
            ))),
        }
    }

    pub fn full_name(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }
}

impl std::fmt::Display for RepoRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.owner, self.name)
    }
}

/// Opaque continuation token for the next page. Its content is provider
/// specific (for GitHub, the `rel="next"` URL); callers only pass it back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageCursor(pub(crate) String);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page<T> {
    pub items: Vec<T>,
    /// Present when more results exist.
    pub next: Option<PageCursor>,
}

impl<T> Page<T> {
    pub fn empty() -> Self {
        Self {
            items: Vec::new(),
            next: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderUser {
    pub login: String,
    pub id: u64,
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Repository {
    pub owner: String,
    pub name: String,
    pub full_name: String,
    pub private: bool,
    pub default_branch: String,
    pub description: Option<Untrusted<String>>,
    pub html_url: String,
    pub clone_url: String,
    pub archived: bool,
    pub fork: bool,
    /// The authenticated account may push.
    pub can_push: bool,
    pub can_admin: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RepoQuery {
    /// List an organisation's repositories instead of everything the account can access.
    pub org: Option<String>,
    pub per_page: Option<u32>,
    pub cursor: Option<PageCursor>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueState {
    Open,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StateFilter {
    #[default]
    Open,
    Closed,
    All,
}

impl StateFilter {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Closed => "closed",
            Self::All => "all",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    pub number: u64,
    pub title: Untrusted<String>,
    pub body: Untrusted<String>,
    pub state: IssueState,
    pub labels: Vec<String>,
    pub assignees: Vec<String>,
    pub author: String,
    pub html_url: String,
    pub comments: u32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub closed_at: Option<DateTime<Utc>>,
    /// Some providers return pull requests from their issue endpoints.
    pub is_pull_request: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IssueQuery {
    pub state: StateFilter,
    /// Issues must carry all of these labels.
    pub labels: Vec<String>,
    /// Only issues updated at or after this time. Results are ordered by update time, oldest first.
    pub since: Option<DateTime<Utc>>,
    pub per_page: Option<u32>,
    pub cursor: Option<PageCursor>,
    /// ETag from a previous identical query: an unchanged result costs no rate limit.
    pub if_none_match: Option<String>,
    /// Keep pull requests in the result. Off by default: an issue list is a list of issues.
    pub include_pull_requests: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueList {
    pub page: Page<Issue>,
    pub etag: Option<String>,
    /// The server confirmed nothing changed since `if_none_match`; `page` is empty.
    pub not_modified: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueComment {
    pub id: u64,
    pub author: String,
    pub body: Untrusted<String>,
    pub html_url: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PullState {
    Open,
    Closed,
    Merged,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequest {
    pub number: u64,
    pub title: Untrusted<String>,
    pub body: Untrusted<String>,
    pub state: PullState,
    pub draft: bool,
    pub head_ref: String,
    pub head_sha: String,
    pub base_ref: String,
    pub author: String,
    pub html_url: String,
    pub labels: Vec<String>,
    pub requested_reviewers: Vec<String>,
    /// `None` while the provider is still computing mergeability.
    pub mergeable: Option<bool>,
    /// Provider's own verdict including branch protection (GitHub: `clean`,
    /// `blocked`, `behind`, `dirty`, `unstable`, `draft`, `unknown`).
    pub mergeable_state: Option<String>,
    pub merge_commit_sha: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub merged_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PullQuery {
    pub state: StateFilter,
    /// Head branch name (same repository).
    pub head: Option<String>,
    pub base: Option<String>,
    pub per_page: Option<u32>,
    pub cursor: Option<PageCursor>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewPullRequest {
    pub title: String,
    pub body: String,
    pub head: String,
    pub base: String,
    pub draft: bool,
    pub labels: Vec<String>,
    pub reviewers: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckState {
    Success,
    Failure,
    Pending,
    /// Completed without a verdict (neutral / skipped): does not block, does not count as green for a required check.
    Neutral,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckSource {
    /// Commit status (legacy status API).
    Status,
    /// Check run (checks API, e.g. GitHub Actions).
    CheckRun,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    pub name: String,
    pub state: CheckState,
    pub source: CheckSource,
    pub url: Option<String>,
}

/// Every status and check run reported for one commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChecksSummary {
    pub head_sha: String,
    pub checks: Vec<Check>,
    /// Results the token may not read. They are not in `checks`.
    #[serde(default)]
    pub unread: Vec<UnreadChecks>,
}

/// A kind of result that the provider refused to show to this token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnreadChecks {
    /// Commit statuses: the token lacks "Commit statuses: read".
    Statuses,
    /// Check runs of other apps than GitHub Actions: no fine-grained token
    /// can read them. The Actions jobs in `checks` were read another way.
    OtherApps,
    /// No check run at all: the token lacks "Actions: read" too.
    CheckRuns,
}

impl ChecksSummary {
    /// Latest state reported under `name`; a failure under that name wins.
    pub fn state_of(&self, name: &str) -> Option<CheckState> {
        let mut found = None;
        for c in self.checks.iter().filter(|c| c.name == name) {
            found = Some(match (found, c.state) {
                (Some(CheckState::Failure), _) | (_, CheckState::Failure) => CheckState::Failure,
                (Some(CheckState::Pending), _) | (_, CheckState::Pending) => CheckState::Pending,
                (Some(CheckState::Success), _) | (_, CheckState::Success) => CheckState::Success,
                _ => CheckState::Neutral,
            });
        }
        found
    }

    pub fn failing(&self) -> Vec<&Check> {
        self.checks
            .iter()
            .filter(|c| c.state == CheckState::Failure)
            .collect()
    }

    pub fn pending(&self) -> Vec<&Check> {
        self.checks
            .iter()
            .filter(|c| c.state == CheckState::Pending)
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewState {
    Approved,
    ChangesRequested,
    Commented,
    Dismissed,
    Pending,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Review {
    pub reviewer: String,
    pub state: ReviewState,
    pub body: Untrusted<String>,
    pub commit_id: Option<String>,
    pub submitted_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeStrategy {
    Merge,
    #[default]
    Squash,
    Rebase,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MergeRequest {
    pub strategy: MergeStrategy,
    /// Merge only if the PR head is still this commit: what was verified is what gets merged.
    pub expected_head_sha: Option<String>,
    pub commit_title: Option<String>,
    pub commit_message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeResult {
    pub merged: bool,
    pub sha: Option<String>,
    pub message: String,
}

/// Branch protection as far as the token can see it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchProtection {
    pub protected: bool,
    /// False when the branch is protected but the token may not read the
    /// rules (needs admin on GitHub). Callers must then assume the strictest case.
    pub details_available: bool,
    pub required_checks: Vec<String>,
    /// Branch must be up to date with the base before merging.
    pub strict_checks: bool,
    pub required_approving_reviews: u32,
    pub require_code_owner_reviews: bool,
    pub enforce_admins: bool,
    pub required_linear_history: bool,
    pub allow_force_pushes: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    pub id: u64,
    pub tag_name: String,
    pub name: Option<String>,
    pub body: Untrusted<String>,
    pub draft: bool,
    pub prerelease: bool,
    pub html_url: String,
    pub created_at: DateTime<Utc>,
    pub published_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewRelease {
    pub tag_name: String,
    /// Branch or commit the tag is created from when it does not exist yet.
    pub target_commitish: Option<String>,
    pub name: Option<String>,
    pub body: String,
    pub draft: bool,
    pub prerelease: bool,
    pub generate_notes: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowRun {
    pub id: u64,
    pub name: Option<String>,
    pub head_branch: Option<String>,
    pub head_sha: String,
    pub event: String,
    /// Provider status string (GitHub: `queued`, `in_progress`, `completed`, …).
    pub status: Option<String>,
    /// Provider conclusion string once completed (`success`, `failure`, …).
    pub conclusion: Option<String>,
    pub html_url: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkflowRunQuery {
    pub branch: Option<String>,
    pub head_sha: Option<String>,
    pub event: Option<String>,
    pub status: Option<String>,
    pub per_page: Option<u32>,
    pub cursor: Option<PageCursor>,
}
