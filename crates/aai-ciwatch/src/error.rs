//! Errors. Messages never carry a token, an Authorization header or a signed
//! log URL: HTTP errors are built from the status and the server's `message` only,
//! and transport errors are stripped of their URL.

use chrono::{DateTime, Utc};

#[derive(Debug, thiserror::Error)]
pub enum CiError {
    #[error("storage: {0}")]
    Storage(String),
    #[error("the git server asks to wait (rate limit); retry after {reset_at:?}")]
    RateLimited { reset_at: Option<DateTime<Utc>> },
    #[error("the git server did not accept the token: {0}")]
    Auth(String),
    #[error("the git server refused access: {0}")]
    Forbidden(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("the git server returned HTTP {status}: {message}")]
    Http { status: u16, message: String },
    #[error("network: {0}")]
    Network(String),
    #[error("unexpected response: {0}")]
    Decode(String),
    #[error("no credential: {0}")]
    MissingCredential(String),
    #[error("invalid: {0}")]
    Invalid(String),
    #[error("application: {0}")]
    App(String),
}

pub type CiResult<T> = Result<T, CiError>;

impl CiError {
    pub fn invalid(m: impl Into<String>) -> Self {
        Self::Invalid(m.into())
    }

    /// The server refused because the token does not have the right (GitHub's
    /// or Forgejo's documented wording). Other refusals (an organisation's
    /// sign-in rule) are not this.
    pub(crate) fn lacks_right(&self) -> bool {
        matches!(self, Self::Forbidden(m)
            if aai_git::lacks_right(m) || aai_git::provider::lacks_scope(m))
    }

    /// Errors that a later poll may not hit (network, 5xx, rate limit).
    pub fn is_transient(&self) -> bool {
        matches!(
            self,
            Self::RateLimited { .. } | Self::Network(_) | Self::Http { status: 500.., .. }
        )
    }
}

impl From<sqlx::Error> for CiError {
    fn from(e: sqlx::Error) -> Self {
        Self::Storage(e.to_string())
    }
}

impl From<aai_storage::StorageError> for CiError {
    fn from(e: aai_storage::StorageError) -> Self {
        Self::Storage(e.to_string())
    }
}

impl From<serde_json::Error> for CiError {
    fn from(e: serde_json::Error) -> Self {
        Self::Decode(e.to_string())
    }
}

impl From<aai_git::GitError> for CiError {
    fn from(e: aai_git::GitError) -> Self {
        // GitError's Display never contains the token (aai-git tests it).
        Self::App(format!("git: {e}"))
    }
}

/// Cut a message to `max` characters on a char boundary.
pub(crate) fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max).collect();
    out.push('…');
    out
}
