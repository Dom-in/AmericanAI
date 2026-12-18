//! Errors of the analytics crate.

use aai_core::CoreError;
use aai_storage::StorageError;

#[derive(Debug, thiserror::Error)]
pub enum AnalyticsError {
    /// The request itself cannot be answered (bad range, unknown section...).
    #[error("invalid analytics request: {0}")]
    Invalid(String),

    #[error("{entity} not found: {id}")]
    NotFound { entity: &'static str, id: String },

    /// A stored value could not be interpreted. Reported, never defaulted:
    /// a figure computed around a corrupt row would be a guess.
    #[error("corrupt record in {table}: {detail}")]
    Corrupt { table: &'static str, detail: String },

    /// Stored reports are immutable.
    #[error("conflict: {0}")]
    Conflict(String),

    #[error("database error: {0}")]
    Database(#[from] sqlx::Error),

    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error(transparent)]
    Storage(#[from] StorageError),
}

impl AnalyticsError {
    pub(crate) fn invalid(msg: impl Into<String>) -> Self {
        Self::Invalid(msg.into())
    }

    pub(crate) fn corrupt(table: &'static str, detail: impl Into<String>) -> Self {
        Self::Corrupt {
            table,
            detail: detail.into(),
        }
    }
}

impl From<AnalyticsError> for CoreError {
    fn from(e: AnalyticsError) -> Self {
        match e {
            AnalyticsError::Invalid(m) => CoreError::Invalid(m),
            AnalyticsError::NotFound { entity, id } => CoreError::NotFound { entity, id },
            AnalyticsError::Conflict(m) => CoreError::Conflict(m),
            AnalyticsError::Corrupt { .. }
            | AnalyticsError::Database(_)
            | AnalyticsError::Json(_)
            | AnalyticsError::Storage(_) => CoreError::Storage(e.to_string()),
        }
    }
}

pub type AnalyticsResult<T> = Result<T, AnalyticsError>;
