//! Error type of the memory subsystem.

use crate::policy::RejectReason;
use aai_core::CoreError;
use aai_storage::StorageError;

#[derive(Debug, thiserror::Error)]
pub enum MemoryError {
    #[error("memory not found: {0}")]
    NotFound(String),

    /// The caller supplied something structurally wrong (empty scope list, bad paging, ...).
    #[error("invalid memory request: {0}")]
    Invalid(String),

    /// The storage policy refused the content (trivial, oversized, or contains a credential).
    #[error("memory rejected: {0}")]
    Rejected(RejectReason),

    #[error("conflict: {0}")]
    Conflict(String),

    /// The embedder failed or returned vectors of the wrong shape.
    #[error("embedding failed: {0}")]
    Embedding(String),

    /// The application-provided summariser failed or returned unusable text.
    #[error("summarisation failed: {0}")]
    Summarise(String),

    /// An export document could not be understood (wrong format or unsupported version).
    #[error("unsupported memory export: {0}")]
    UnsupportedExport(String),

    #[error(transparent)]
    Storage(#[from] StorageError),
}

pub type MemoryResult<T> = Result<T, MemoryError>;

impl From<sqlx::Error> for MemoryError {
    fn from(e: sqlx::Error) -> Self {
        Self::Storage(StorageError::Sqlx(e))
    }
}

impl From<serde_json::Error> for MemoryError {
    fn from(e: serde_json::Error) -> Self {
        Self::Storage(StorageError::Json(e))
    }
}

impl From<MemoryError> for CoreError {
    fn from(e: MemoryError) -> Self {
        match e {
            MemoryError::NotFound(id) => CoreError::NotFound {
                entity: "memory",
                id,
            },
            MemoryError::Invalid(m) => CoreError::Invalid(m),
            MemoryError::Rejected(r) => CoreError::Invalid(format!("memory rejected: {r}")),
            MemoryError::Conflict(m) => CoreError::Conflict(m),
            MemoryError::Embedding(m) => CoreError::Provider(format!("embedding failed: {m}")),
            MemoryError::Summarise(m) => CoreError::Provider(format!("summarisation failed: {m}")),
            MemoryError::UnsupportedExport(m) => {
                CoreError::Invalid(format!("unsupported memory export: {m}"))
            }
            MemoryError::Storage(s) => s.into(),
        }
    }
}
