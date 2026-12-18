use thiserror::Error;

/// Errors from settings storage and from the Discord connection.
///
/// Connection errors are expected (Discord is often not running); the service
/// turns them into a [`crate::PresenceStatus`] and never surfaces them as
/// failures of the app.
#[derive(Debug, Error)]
pub enum PresenceError {
    #[error("storage: {0}")]
    Storage(#[from] aai_storage::StorageError),
    #[error("discord connection: {0}")]
    Io(#[from] std::io::Error),
    #[error("discord protocol: {0}")]
    Protocol(String),
    #[error("discord refused the request ({code}): {message}")]
    Refused { code: i64, message: String },
    #[error("discord did not answer in time")]
    Timeout,
}

pub type PresenceResult<T> = Result<T, PresenceError>;
