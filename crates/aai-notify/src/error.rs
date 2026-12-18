//! Errors. Nothing in this crate swallows a failure: invalid preferences,
//! unreadable stored preferences and sink failures are all reported.

/// Why a notification operation failed.
#[derive(Debug, thiserror::Error)]
pub enum NotifyError {
    /// Preferences that break a rule (a rate limit of zero, a chatty kind
    /// set to toast, an empty quiet-hours window).
    #[error("invalid notification preferences: {0}")]
    InvalidPrefs(String),
    /// The stored preferences could not be read or written.
    #[error("notification preferences storage: {0}")]
    Storage(#[from] aai_storage::StorageError),
    /// The sink (the OS toast or badge API) refused a delivery.
    #[error("notification sink: {0}")]
    Sink(String),
}

pub type NotifyResult<T> = Result<T, NotifyError>;
