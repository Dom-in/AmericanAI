//! Error type for repository integration.
//!
//! One enum covers local Git, the provider HTTP layer, policy refusals and
//! persistence, classified so callers can react (retry after a rate limit,
//! ask for a new token, show the policy report) instead of parsing strings.
//! No variant ever carries a credential: command lines and stderr are redacted
//! before they are stored here.

use crate::policy::PolicyReport;
use aai_core::CoreError;
use chrono::{DateTime, Utc};
use std::time::Duration;
use thiserror::Error;

pub type GitResult<T> = Result<T, GitError>;

#[derive(Debug, Error)]
pub enum GitError {
    /// The `git` executable could not be started at all.
    #[error("could not run git: {0}")]
    GitUnavailable(String),

    /// Git's own files are being replaced (see [`crate::local::GitGate`]).
    #[error("Git is being updated; try again when that has finished")]
    Updating,

    /// A git command exited unsuccessfully.
    #[error("git {command} failed (exit code {}): {stderr}", code.map(|c| c.to_string()).unwrap_or_else(|| "none".into()))]
    Command {
        command: String,
        code: Option<i32>,
        stderr: String,
    },

    #[error("git {command} timed out after {seconds}s")]
    Timeout { command: String, seconds: u64 },

    /// The remote refused the push (non-fast-forward, hook, protection).
    #[error("push rejected: {0}")]
    PushRejected(String),

    #[error("could not parse git output: {0}")]
    Parse(String),

    #[error("io error: {0}")]
    Io(String),

    #[error("invalid input: {0}")]
    Invalid(String),

    #[error("{entity} not found: {id}")]
    NotFound { entity: &'static str, id: String },

    #[error("conflict: {0}")]
    Conflict(String),

    /// The repository policy refused the operation. The report lists every violation.
    #[error("repository policy refused {operation}: {}", report.summary())]
    PolicyDenied {
        operation: &'static str,
        report: Box<PolicyReport>,
    },

    /// A merge was requested while its requirements do not hold.
    #[error("not ready to merge: {}", blockers.join("; "))]
    NotReady { blockers: Vec<String> },

    #[error("authentication failed: {0}")]
    Auth(String),

    #[error("forbidden: {0}")]
    Forbidden(String),

    #[error("rate limited{}", reset_at.map(|t| format!(" until {}", t.to_rfc3339())).unwrap_or_default())]
    RateLimited {
        reset_at: Option<DateTime<Utc>>,
        retry_after: Option<Duration>,
    },

    /// The provider rejected the request as semantically invalid (HTTP 422).
    #[error("provider rejected the request: {0}")]
    Validation(String),

    #[error("provider server error ({status}): {message}")]
    Server { status: u16, message: String },

    #[error("network error: {0}")]
    Network(String),

    #[error("unexpected provider response: {0}")]
    Decode(String),

    #[error("missing credential: {0}")]
    MissingCredential(String),

    #[error("credential store error: {0}")]
    TokenStore(String),

    #[error("not supported: {0}")]
    Unsupported(String),

    /// A token was offered for an account of another provider. Refused
    /// before the token is sent anywhere.
    #[error(
        "provider_mismatch: this account is a {account:?} account; a {requested:?} token cannot replace its token"
    )]
    ProviderMismatch {
        account: crate::provider::ProviderKind,
        requested: crate::provider::ProviderKind,
    },

    /// The application's issue sink failed while handling a pickup.
    #[error("issue sink error: {0}")]
    Sink(String),

    #[error(transparent)]
    Storage(#[from] aai_storage::StorageError),
}

impl GitError {
    pub fn not_found(entity: &'static str, id: impl ToString) -> Self {
        Self::NotFound {
            entity,
            id: id.to_string(),
        }
    }

    pub fn invalid(msg: impl Into<String>) -> Self {
        Self::Invalid(msg.into())
    }

    /// Stable machine-readable identifier.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::GitUnavailable(_) => "git_unavailable",
            Self::Updating => "git_updating",
            Self::Command { .. } => "git_command",
            Self::Timeout { .. } => "timeout",
            Self::PushRejected(_) => "push_rejected",
            Self::Parse(_) => "parse",
            Self::Io(_) => "io",
            Self::Invalid(_) => "invalid",
            Self::NotFound { .. } => "not_found",
            Self::Conflict(_) => "conflict",
            Self::PolicyDenied { .. } => "policy_denied",
            Self::NotReady { .. } => "not_ready",
            Self::Auth(_) => "auth",
            Self::Forbidden(_) => "forbidden",
            Self::RateLimited { .. } => "rate_limited",
            Self::Validation(_) => "validation",
            Self::Server { .. } => "server",
            Self::Network(_) => "network",
            Self::Decode(_) => "decode",
            Self::MissingCredential(_) => "missing_credential",
            Self::TokenStore(_) => "token_store",
            Self::Unsupported(_) => "unsupported",
            Self::ProviderMismatch { .. } => "provider_mismatch",
            Self::Sink(_) => "sink",
            Self::Storage(_) => "storage",
        }
    }

    /// Whether retrying the same call later can succeed without any change.
    pub fn is_transient(&self) -> bool {
        matches!(
            self,
            Self::RateLimited { .. }
                | Self::Server { .. }
                | Self::Network(_)
                | Self::Timeout { .. }
                | Self::Updating
        )
    }
}

impl From<sqlx::Error> for GitError {
    fn from(e: sqlx::Error) -> Self {
        Self::Storage(e.into())
    }
}

impl From<serde_json::Error> for GitError {
    fn from(e: serde_json::Error) -> Self {
        Self::Storage(e.into())
    }
}

impl From<std::io::Error> for GitError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e.to_string())
    }
}

impl From<GitError> for CoreError {
    fn from(e: GitError) -> Self {
        match e {
            GitError::NotFound { entity, id } => CoreError::NotFound { entity, id },
            GitError::Invalid(m) | GitError::Validation(m) => CoreError::Invalid(m),
            GitError::Conflict(m) | GitError::PushRejected(m) => CoreError::Conflict(m),
            e @ GitError::Updating => CoreError::Conflict(e.to_string()),
            e @ GitError::ProviderMismatch { .. } => CoreError::Invalid(e.to_string()),
            e @ (GitError::PolicyDenied { .. }
            | GitError::NotReady { .. }
            | GitError::Forbidden(_)) => CoreError::PermissionDenied(e.to_string()),
            GitError::Storage(s) => s.into(),
            e @ (GitError::Auth(_)
            | GitError::RateLimited { .. }
            | GitError::Server { .. }
            | GitError::Network(_)
            | GitError::Decode(_)
            | GitError::MissingCredential(_)
            | GitError::Unsupported(_)) => CoreError::Provider(e.to_string()),
            e => CoreError::Internal(e.to_string()),
        }
    }
}

pub(crate) fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &s[..end])
}
