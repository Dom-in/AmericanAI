//! Error type. Git and provider failures keep their classification from
//! `aai-git`; nothing here carries a credential (aai-git redacts stderr).

use aai_git::GitError;
use aai_storage::StorageError;
use thiserror::Error;

pub type SyncResult<T> = Result<T, SyncError>;

#[derive(Debug, Error)]
pub enum SyncError {
    #[error(transparent)]
    Git(#[from] GitError),

    #[error("storage error: {0}")]
    Storage(#[from] StorageError),

    #[error("invalid input: {0}")]
    Invalid(String),

    #[error("{entity} not found: {id}")]
    NotFound { entity: &'static str, id: String },

    /// Only a person may do this (settings changes, manual syncs).
    #[error("not authorised: {0}")]
    NotAuthorised(String),

    /// Work is held by the global emergency stop.
    #[error("the emergency stop is engaged")]
    EmergencyStop,

    /// Another sync of the same repository (or another tick) is running.
    #[error("busy: {0}")]
    Busy(String),

    /// The application's task service or approval hook failed.
    #[error("{0}")]
    App(String),
}

impl SyncError {
    pub fn invalid(msg: impl Into<String>) -> Self {
        Self::Invalid(msg.into())
    }

    pub fn not_found(entity: &'static str, id: impl ToString) -> Self {
        Self::NotFound {
            entity,
            id: id.to_string(),
        }
    }
}

impl From<sqlx::Error> for SyncError {
    fn from(e: sqlx::Error) -> Self {
        Self::Storage(e.into())
    }
}

impl From<serde_json::Error> for SyncError {
    fn from(e: serde_json::Error) -> Self {
        Self::Storage(e.into())
    }
}

/// Cut `text` to at most `max` characters on a character boundary.
pub(crate) fn clip(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &text[..i]),
        None => text.to_string(),
    }
}
