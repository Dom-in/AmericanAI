//! RivoBot CI watch.
//!
//! AI employees open pull requests on repositories whose CI (GitHub Actions)
//! takes a long time. This crate notices when CI fails on such a PR and gives
//! the employee who owns it one fix task, with the failing step and a bounded,
//! fenced excerpt of the log.
//!
//! - Which PRs: open PRs recorded in `git_trace` (written by `aai-git` when an
//!   employee opens a PR), on repositories where the owner enabled CI watch
//!   and that are selected for agents ([`RepoSelection`]).
//! - How: per PR, the PR head, the workflow runs for the head SHA and the
//!   check runs of other apps, each a conditional request (ETag). A 304 does
//!   not count against GitHub's rate limit. Rate limits pause the repository
//!   until GitHub's reset time; other errors back off exponentially per PR.
//! - Not the agent's fault, no task: cancelled runs, runs of superseded
//!   commits, runner losses, jobs that never started, timeouts without test
//!   output. These are looked at again later.
//! - Exactly one task per (PR, head SHA), claimed in `BEGIN IMMEDIATE`. After
//!   `max_fix_attempts` (default 3) tasks in a failing streak, the owner is
//!   notified once instead. A green head resets the streak.
//! - Flaky: a commit that failed and then passed on a re-run has its failed
//!   steps recorded as possibly flaky.
//! - Read-only on GitHub: the client has no method that writes. It never
//!   re-runs workflows, comments or pushes.
//! - Logs are untrusted: they reach the task only inside
//!   `aai_tools::fence_untrusted`.
//!
//! The same tick also turns review comments by listed GitHub logins into fix
//! tasks; see [`comments`].
//!
//! Forgejo repositories are watched too, through Forgejo's own routes
//! ([`Host::Forgejo`], `forgejo.rs`): commit statuses and Actions runs for
//! test results, reviews and their line comments for review comments. Forgejo
//! has no job log route, so its fix tasks name the failed checks without log
//! lines.
//!
//! Entry point: [`CiWatcher::tick`]; read side: [`CiWatcher::status`].
//! See `WIRING.md` for the application side.

pub mod api;
pub mod classify;
pub mod comments;
pub mod error;
mod failure;
mod forgejo;
pub mod logs;
pub mod model;
mod poll;
pub mod seams;
mod status;
pub mod store;
pub mod text;
pub mod users;
mod watcher;

pub use api::{Fetched, GitHubApi, Host, LogTail, RestGitHub};
pub use comments::{
    CommentAlert, CommentOutcome, CommentSettings, CommentTaskRequest,
    FORGEJO_COMMENT_FENCE_SOURCE, PrCommentStatus,
};
pub use error::{CiError, CiResult};
pub use model::{CiState, FlakyRecord, PrCiStatus, WatchConfig, WatchSettings};
pub use seams::{
    ClientFactory, FixTaskSink, OwnerNotifier, RepoSelection, RepoSyncSelection,
    StoredAccountClients, TaskServiceSink, WorkGate,
};
pub use store::{CiStore, Claim};
pub use text::{FENCE_SOURCE, FORGEJO_FENCE_SOURCE, FixTaskRequest, OwnerAlert};
pub use users::{GitHubUser, find_user};
pub use watcher::{CiWatcher, PrOutcome, TickReport};
