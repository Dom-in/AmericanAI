//! Error type of the crate.

use aai_core::CoreError;
use aai_storage::StorageError;
use thiserror::Error;

/// Everything that can go wrong while driving or observing a real application.
///
/// The variants separate "the application did not behave as expected"
/// (`NotFound`, `Timeout`, `ProcessExited`) from "the harness could not do its
/// job" (`Windows`, `Io`, `Storage`), because the runner reports the former as a
/// failed test and the latter as a test error.
#[derive(Debug, Error)]
pub enum WinTestError {
    /// The operation needs Windows; this build runs elsewhere.
    #[error("not supported on this platform: {0}")]
    Unsupported(&'static str),

    #[error("{op} failed: {message}")]
    Windows { op: &'static str, message: String },

    #[error("io error: {0}")]
    Io(String),

    #[error("timed out after {waited_ms} ms waiting for {what}")]
    Timeout { what: String, waited_ms: u64 },

    /// A window or UI element that was looked for does not exist.
    #[error("not found: {0}")]
    NotFound(String),

    #[error("invalid selector {selector:?}: {reason}")]
    InvalidSelector { selector: String, reason: String },

    /// The element exists but does not implement the requested UIA pattern.
    #[error("element {element} does not support the {pattern} pattern")]
    PatternUnsupported {
        pattern: &'static str,
        element: String,
    },

    #[error("the process has exited (exit code {code:#x})")]
    ProcessExited { code: u32 },

    /// The application was reachable but did not show the expected state.
    #[error("expected {expected}, but found {actual}")]
    Assertion { expected: String, actual: String },

    /// The emergency-stop flag was raised.
    #[error("cancelled")]
    Cancelled,

    #[error("invalid input: {0}")]
    Invalid(String),

    #[error("image error: {0}")]
    Image(String),

    #[error(transparent)]
    Storage(#[from] StorageError),
}

pub type Result<T> = std::result::Result<T, WinTestError>;

impl WinTestError {
    pub(crate) fn io(context: impl std::fmt::Display, e: std::io::Error) -> Self {
        Self::Io(format!("{context}: {e}"))
    }

    /// True when the error describes application behaviour (a test failure)
    /// rather than a harness problem (a test error).
    pub fn is_application_failure(&self) -> bool {
        matches!(
            self,
            Self::Timeout { .. }
                | Self::NotFound(_)
                | Self::PatternUnsupported { .. }
                | Self::ProcessExited { .. }
                | Self::Assertion { .. }
        )
    }
}

impl From<sqlx::Error> for WinTestError {
    fn from(e: sqlx::Error) -> Self {
        Self::Storage(StorageError::Sqlx(e))
    }
}

impl From<serde_json::Error> for WinTestError {
    fn from(e: serde_json::Error) -> Self {
        Self::Storage(StorageError::Json(e))
    }
}

impl From<WinTestError> for CoreError {
    fn from(e: WinTestError) -> Self {
        match e {
            WinTestError::Invalid(m) => CoreError::Invalid(m),
            WinTestError::InvalidSelector { .. } => CoreError::Invalid(e.to_string()),
            WinTestError::NotFound(what) => CoreError::NotFound {
                entity: "ui target",
                id: what,
            },
            WinTestError::Storage(s) => s.into(),
            other => CoreError::Internal(other.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_into_core_error_with_stable_codes() {
        assert_eq!(
            CoreError::from(WinTestError::Invalid("x".into())).code(),
            "invalid"
        );
        assert_eq!(
            CoreError::from(WinTestError::NotFound("#ok".into())).code(),
            "not_found"
        );
        assert_eq!(CoreError::from(WinTestError::Cancelled).code(), "internal");
        assert_eq!(
            CoreError::from(WinTestError::Storage(StorageError::Corrupt("c".into()))).code(),
            "storage"
        );
    }

    #[test]
    fn separates_application_failures_from_harness_errors() {
        assert!(WinTestError::NotFound("x".into()).is_application_failure());
        assert!(
            WinTestError::Timeout {
                what: "w".into(),
                waited_ms: 1
            }
            .is_application_failure()
        );
        assert!(!WinTestError::Io("disk".into()).is_application_failure());
        assert!(!WinTestError::Unsupported("x").is_application_failure());
    }
}
