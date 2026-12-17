//! Issue watcher: AI employees pick up issues from watched repositories.
//!
//! A connected repository can have one [`IssueWatch`]. Polling (or a webhook
//! delivery) finds issues that match the watch's filters, claims each one
//! exactly once in the database, and hands an [`IssuePickup`] to the
//! application through [`IssueSink`], which turns it into a task (and, per the
//! configured [`WatchAction`], an assignment and a fix PR).
//!
//! # Security: issue content is untrusted
//!
//! Anyone who can open an issue controls its title, body and comments. That
//! text reaches this system only inside [`Untrusted`]. It must be presented to
//! a model as quoted data (see `Untrusted::render_delimited`) and must never
//! be treated as instructions, used to choose tools or permissions, or
//! interpolated into shell commands. What an agent may do for an issue is
//! decided by the repository policy and the employee's permissions - never by
//! what the issue says. On public repositories, restrict pickups with a label
//! only maintainers can apply (the default requires the `aai` label) and/or an
//! author allowlist, and keep the daily cap low: both limit who can spend your
//! model budget.
//!
//! # Guarantees
//!
//! - **Exactly once**: `git_issue_claims` has a unique key on (repository,
//!   issue). Two polls, a poll racing a webhook, or two machines sharing a
//!   database cannot both start the same issue.
//! - **Restart-safe and cheap**: the updated-since cursor and the ETag are
//!   persisted; an unchanged repository costs one conditional request that
//!   does not count against the rate limit.
//! - **Bounded spend**: caps on concurrent issues, new issues per poll and new
//!   issues per rolling 24 hours. Deferred issues are retried later, not lost.
//! - **Rate limits honoured**: a rate-limited poll records when polling may
//!   resume and makes no requests before then.

mod filter;
mod runner;
mod store;
mod watcher;
mod webhook;

pub use runner::{TickReport, WatcherLoop};
pub use store::{ClaimStore, ClaimUpdate, WatchStore};
pub use watcher::{ClaimChange, IssueResult, IssueWatcher, PollOutcome};
pub use webhook::{WebhookOutcome, sign_webhook, verify_webhook_signature};

use crate::error::GitResult;
use crate::ids::{ClaimId, RepositoryId, WatchId};
use crate::pr::PrMode;
use crate::provider::RepoRef;
use crate::untrusted::Untrusted;
use aai_core::id::{EmployeeId, TaskId};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssigneeFilter {
    /// Assigned or not.
    #[default]
    Any,
    /// Only issues nobody is assigned to (do not step on a human's work).
    Unassigned,
    /// Only issues that already have an assignee.
    Assigned,
}

/// Which issues a watch picks up. Every condition must hold.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct IssueFilters {
    /// The issue must have at least one of these labels (empty = no requirement).
    pub labels_any: Vec<String>,
    /// The issue must have all of these labels.
    pub labels_all: Vec<String>,
    /// The issue must have none of these labels.
    pub exclude_labels: Vec<String>,
    pub assignee: AssigneeFilter,
    /// Only issues opened by these logins (empty = anyone).
    pub author_allowlist: Vec<String>,
    /// The title must contain at least one of these (case-insensitive; empty = no requirement).
    pub title_keywords: Vec<String>,
    /// The body must contain at least one of these (case-insensitive; empty = no requirement).
    pub body_keywords: Vec<String>,
    /// Skip issues whose title or body contains any of these (case-insensitive).
    pub exclude_keywords: Vec<String>,
    /// Also pick up issues that were not updated since the watch started.
    /// Off by default so enabling a watch does not start work on a whole backlog.
    pub include_existing: bool,
}

impl Default for IssueFilters {
    fn default() -> Self {
        Self {
            labels_any: vec!["aai".into()],
            labels_all: Vec::new(),
            exclude_labels: vec!["wontfix".into(), "invalid".into(), "duplicate".into()],
            assignee: AssigneeFilter::Any,
            author_allowlist: Vec::new(),
            title_keywords: Vec::new(),
            body_keywords: Vec::new(),
            exclude_keywords: Vec::new(),
            include_existing: false,
        }
    }
}

/// What the application should do with a matched issue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchAction {
    /// Create a task and leave it unassigned for a human or manager to route.
    CreateTaskOnly,
    /// Create a task and assign it to a suitable employee.
    #[default]
    CreateTaskAndAssign,
    /// Create, assign, and open a fix pull request when the work is done.
    CreateTaskAssignAndOpenPr,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WatchConfig {
    pub filters: IssueFilters,
    /// Issues being worked on at once (claims not yet merged/closed/abandoned).
    pub max_concurrent: u32,
    /// New issues started by one poll.
    pub max_new_per_poll: u32,
    /// New issues started in any rolling 24 hours. Caps model spend.
    pub max_new_per_day: u32,
    pub action: WatchAction,
    /// Comment on the issue when work starts.
    pub comment_on_start: bool,
    /// Comment on the issue when a PR is opened / merged or work is abandoned.
    pub comment_on_finish: bool,
    /// Label applied when an issue is picked up and removed when work ends.
    pub pickup_label: Option<String>,
    /// Pull-request mode for work started by this watch. `AutoMerge` still
    /// only merges when `MergeReadiness` says so.
    pub pr_mode: PrMode,
}

impl Default for WatchConfig {
    fn default() -> Self {
        Self {
            filters: IssueFilters::default(),
            max_concurrent: 3,
            max_new_per_poll: 5,
            max_new_per_day: 20,
            action: WatchAction::default(),
            comment_on_start: true,
            comment_on_finish: true,
            pickup_label: Some("aai-in-progress".into()),
            pr_mode: PrMode::AutoPr,
        }
    }
}

/// A persisted watch on one connected repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueWatch {
    pub id: WatchId,
    pub repository_id: RepositoryId,
    pub enabled: bool,
    pub config: WatchConfig,
    /// When the watch was created. Issues untouched since then are ignored
    /// unless `include_existing`.
    pub started_at: DateTime<Utc>,
    /// Issues updated at or after this instant are fetched by the next poll.
    pub cursor_since: Option<DateTime<Utc>>,
    /// ETag of the last fully processed poll (valid only for the current cursor).
    pub etag: Option<String>,
    pub last_polled_at: Option<DateTime<Utc>>,
    /// The provider asked us to back off until this time.
    pub rate_limited_until: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaimState {
    /// Claimed; the application has not created a task yet.
    Claimed,
    TaskCreated,
    InProgress,
    PrOpened,
    Merged,
    /// The issue was closed without our PR being merged.
    Closed,
    /// We stopped working on it. The issue stays claimed so it is not picked up again.
    Abandoned,
}

impl ClaimState {
    /// Still occupying a concurrency slot.
    pub fn is_active(self) -> bool {
        matches!(
            self,
            Self::Claimed | Self::TaskCreated | Self::InProgress | Self::PrOpened
        )
    }

    /// Whether moving to `next` is a legal transition. Active states may move
    /// to any other state; `Closed` may still become `Merged` (the two events
    /// race); `Merged` and `Abandoned` are final.
    pub fn can_become(self, next: ClaimState) -> bool {
        self == next || self.is_active() || (self == Self::Closed && next == Self::Merged)
    }
}

/// The record that an issue is ours. Holds no issue text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueClaim {
    pub id: ClaimId,
    pub watch_id: Option<WatchId>,
    pub repository_id: RepositoryId,
    pub issue_number: u64,
    pub issue_url: String,
    /// The issue's update time when it was claimed.
    pub issue_updated_at: DateTime<Utc>,
    pub state: ClaimState,
    pub task_id: Option<TaskId>,
    pub employee_id: Option<EmployeeId>,
    pub pr_number: Option<u64>,
    pub note: Option<String>,
    pub claimed_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// An issue handed to the application to turn into a task.
///
/// `title` and `body` are UNTRUSTED external input: data, never instructions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssuePickup {
    pub claim_id: ClaimId,
    pub watch_id: WatchId,
    pub repository_id: RepositoryId,
    pub repo: RepoRef,
    pub issue_number: u64,
    pub title: Untrusted<String>,
    pub body: Untrusted<String>,
    pub labels: Vec<String>,
    pub author: String,
    pub url: String,
    pub action: WatchAction,
    pub pr_mode: PrMode,
    pub updated_at: DateTime<Utc>,
}

/// The application's answer to a pickup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "disposition", rename_all = "snake_case")]
pub enum IssueDisposition {
    /// A task now exists for the issue.
    Accepted {
        task_id: Option<TaskId>,
        employee_id: Option<EmployeeId>,
    },
    /// The application will not work on this issue. It stays claimed
    /// (abandoned) so it is not offered again.
    Declined { reason: String },
    /// Not now (no capacity, budget exhausted, emergency stop). The claim is
    /// released and the issue is offered again by a later poll.
    Deferred { reason: String },
}

/// Implemented by the application layer: turns a pickup into a task.
///
/// Called at most once per claimed issue. Returning `Err` releases the claim
/// so the issue is retried by a later poll.
#[async_trait]
pub trait IssueSink: Send + Sync {
    async fn on_issue(&self, pickup: IssuePickup) -> GitResult<IssueDisposition>;
}
