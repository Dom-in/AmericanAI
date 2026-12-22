//! AmericanAI repository integration.
//!
//! AI employees develop real software, so they need real version control with
//! real guard rails. This crate provides:
//!
//! - [`local`]: a typed async wrapper over the installed `git` executable
//!   (status, branches, commits per employee identity, diffs with size caps,
//!   fetch/push with credentials kept out of command lines and config, merges
//!   that report conflicts).
//! - [`worktree`]: one isolated `git worktree` per agent/task, a persisted
//!   registry, reconciliation after restarts, and detection of files changed
//!   by more than one active worktree before integration.
//! - [`policy`]: the typed repository policy and the pure
//!   [`policy::evaluate_change`] engine (protected branches, blocked paths,
//!   keywords with exclusions, secret detection, dependency restrictions,
//!   size limits, review/test requirements).
//! - [`provider`]: the [`GitProvider`] abstraction and its GitHub REST
//!   implementation. Only GitHub is implemented.
//! - [`accounts`]: persisted provider accounts and connected repositories;
//!   tokens live in a [`TokenStore`], the database holds a reference only.
//! - [`pr`]: pull-request modes (manual / auto PR / auto merge), naming
//!   templates, [`pr::merge_readiness`] and traceability records.
//! - [`service`]: [`GitService`], the layer agents go through, which enforces
//!   the policy at commit, push and pull-request time and gates merging.
//! - [`watch`]: the issue watcher - poll or ingest webhooks, claim each issue
//!   exactly once, hand it to the application as an [`watch::IssuePickup`].
//!
//! This crate refers to projects, tasks and employees only by their typed ids
//! from `aai_core::id`; it does not depend on the subsystems that own them.

pub mod accounts;
pub mod error;
pub mod ids;
pub mod local;
pub mod policy;
pub mod pr;
pub mod provider;
pub mod service;
pub mod token;
pub mod untrusted;
pub mod watch;
pub mod worktree;

/// Domain of the employees' commit addresses. It is not deliverable by
/// design, and never the owner's own address.
pub const EMPLOYEE_EMAIL_DOMAIN: &str = "employees.americanai.invalid";

pub use accounts::{AccountStore, AuthKind, ConnectedRepo, GitAccount, RepoStore};
pub use error::{GitError, GitResult};
pub use ids::{ClaimId, GitAccountId, ProposalId, RepositoryId, TraceId, WatchId, WorktreeId};
pub use local::{GitAuth, GitCli, GitHold, Identity, Repo};
pub use policy::{ChangeSet, PolicyReport, RepoPolicy, Violation, evaluate_change};
pub use pr::{MergeReadiness, PrMode, Templates, TraceRecord, TraceStore, merge_readiness};
pub use provider::{
    DefaultProviderFactory, ForgejoProvider, GitHubProvider, GitProvider, ProviderFactory,
    ProviderKind, RepoRef, lacks_right,
};
pub use service::{GitService, PullRequestOpened, StoredCredentials};
pub use token::{MemoryTokenStore, TokenStore, token_ref};
pub use untrusted::Untrusted;
pub use watch::{
    IssueDisposition, IssuePickup, IssueSink, IssueWatch, IssueWatcher, WatchConfig, WatcherLoop,
};
pub use worktree::{HostAddress, ManagedWorktree, StartPoint, WorktreeManager};
