use thiserror::Error;

/// Errors of the job profile library. Every variant carries a message meant
/// for the person who made the request.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum JobsError {
    /// The profile (or authorisation record) is malformed.
    #[error("invalid job profile: {0}")]
    Invalid(String),
    #[error("not found: {0}")]
    NotFound(String),
    /// A title clash, or the profile changed since it was read.
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("permission denied: {0}")]
    PermissionDenied(String),
    /// Built-in profiles cannot be edited or deleted.
    #[error("read-only: {0}")]
    ReadOnly(String),
    #[error("storage error: {0}")]
    Storage(String),
    /// A stored row could not be decoded.
    #[error("corrupt record: {0}")]
    Corrupt(String),
}

pub type JobsResult<T> = Result<T, JobsError>;

impl From<sqlx::Error> for JobsError {
    fn from(e: sqlx::Error) -> Self {
        JobsError::Storage(e.to_string())
    }
}

impl From<aai_storage::StorageError> for JobsError {
    fn from(e: aai_storage::StorageError) -> Self {
        JobsError::Storage(e.to_string())
    }
}
