//! Errors of the staffing subsystem.

use aai_storage::StorageError;
use serde::Serialize;
use std::fmt;

/// One reason a chain was rejected, pointing at the step when there is one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChainProblem {
    /// Zero-based index of the step, `None` for the chain as a whole.
    pub step: Option<usize>,
    /// The step's `id`, so the block editor can highlight the block.
    pub step_id: Option<String>,
    pub message: String,
}

impl ChainProblem {
    pub fn chain(message: impl Into<String>) -> Self {
        Self {
            step: None,
            step_id: None,
            message: message.into(),
        }
    }

    pub fn step(index: usize, id: &str, message: impl Into<String>) -> Self {
        Self {
            step: Some(index),
            step_id: (!id.is_empty()).then(|| id.to_string()),
            message: message.into(),
        }
    }
}

impl fmt::Display for ChainProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.step {
            Some(i) => write!(f, "step {}: {}", i + 1, self.message),
            None => f.write_str(&self.message),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StaffingError {
    #[error("invalid: {0}")]
    Invalid(String),
    #[error("not allowed: {0}")]
    PermissionDenied(String),
    #[error("not found: {0}")]
    NotFound(String),
    /// Someone else changed the record first (stale `expected_version`), or an
    /// equivalent record already exists.
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("the chain was rejected: {}", join(.0))]
    ChainRejected(Vec<ChainProblem>),
    #[error(transparent)]
    Storage(#[from] StorageError),
}

fn join(problems: &[ChainProblem]) -> String {
    problems
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("; ")
}

impl From<sqlx::Error> for StaffingError {
    fn from(e: sqlx::Error) -> Self {
        Self::Storage(StorageError::Sqlx(e))
    }
}

impl From<serde_json::Error> for StaffingError {
    fn from(e: serde_json::Error) -> Self {
        Self::Storage(StorageError::Json(e))
    }
}

pub type StaffingResult<T> = Result<T, StaffingError>;
