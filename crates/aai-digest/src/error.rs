use aai_core::CoreError;
use aai_storage::sqlx;

/// Why a digest could not be produced. Nothing here is swallowed: a query
/// that fails, or a row that cannot be read, fails the whole call.
#[derive(Debug, thiserror::Error)]
pub enum DigestError {
    #[error("database error: {0}")]
    Database(#[from] sqlx::Error),
    /// A stored value is not what the schema promises (a timestamp that is
    /// not RFC 3339, a negative count).
    #[error("corrupt record: {0}")]
    Corrupt(String),
    /// The caller asked for something that cannot be answered (an offset
    /// outside +-18 hours, a date at the edge of the calendar).
    #[error("invalid input: {0}")]
    Invalid(String),
}

pub type DigestResult<T> = Result<T, DigestError>;

impl From<aai_storage::StorageError> for DigestError {
    fn from(e: aai_storage::StorageError) -> Self {
        match e {
            aai_storage::StorageError::Sqlx(e) => Self::Database(e),
            other => Self::Corrupt(other.to_string()),
        }
    }
}

impl From<DigestError> for CoreError {
    fn from(e: DigestError) -> Self {
        match e {
            DigestError::Invalid(m) => CoreError::Invalid(m),
            other => CoreError::Storage(other.to_string()),
        }
    }
}
