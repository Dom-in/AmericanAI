//! Errors. No variant ever carries a credential: channel errors are scrubbed
//! by the channel before they are built, and credential-store errors are
//! reduced to a fixed message.

use thiserror::Error;

/// A failure talking to the owner channel's servers.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ChannelError {
    /// The service asked us to wait (Telegram: HTTP 429 with
    /// `parameters.retry_after`). Nothing is sent until then.
    #[error("rate limited by the channel; retry after {0} s")]
    RateLimited(u64),
    /// The credential was refused (Telegram: 401).
    #[error("the channel refused the credentials")]
    Unauthorized,
    /// Another consumer holds the update stream (Telegram: 409, e.g. a webhook is set).
    #[error("channel conflict: {0}")]
    Conflict(String),
    /// Network trouble or a server error; retried with back-off.
    #[error("channel unavailable: {0}")]
    Transient(String),
    /// The request was refused for another reason (bad chat id, message too long, ...).
    #[error("channel request refused: {0}")]
    Rejected(String),
}

#[derive(Debug, Error)]
pub enum LinkError {
    #[error("{0}")]
    Invalid(String),
    #[error("the owner link is not set up; enable it at the desk first")]
    NotSetUp,
    #[error("the owner link is not paired")]
    NotPaired,
    /// Setup, pairing and resume are for a person at the desk with a
    /// verified session; employees, automations and devices are refused.
    /// Setting up and pairing need the owner role, signed in at the desk.
    #[error("only the owner, signed in at the desk, can change the owner link")]
    NotAuthorised,
    #[error("disabling the owner link needs confirmation")]
    NeedsConfirmation,
    #[error("storage error: {0}")]
    Storage(String),
    /// Fixed text: a credential-store message never reaches callers.
    #[error("the credential store could not be used")]
    Secret,
    #[error(transparent)]
    Channel(#[from] ChannelError),
}

pub type LinkResult<T> = Result<T, LinkError>;

impl From<sqlx::Error> for LinkError {
    fn from(e: sqlx::Error) -> Self {
        LinkError::Storage(e.to_string())
    }
}

impl From<aai_storage::StorageError> for LinkError {
    fn from(e: aai_storage::StorageError) -> Self {
        LinkError::Storage(e.to_string())
    }
}
