//! Error type of the automation engine.

use crate::validate::ValidationProblem;
use aai_core::CoreError;
use aai_storage::StorageError;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AutomationError {
    #[error("{entity} not found: {id}")]
    NotFound { entity: &'static str, id: String },

    /// The definition failed validation. Every problem found is listed, not just the first.
    #[error("workflow definition is invalid: {}", summarize(.0))]
    Invalid(Vec<ValidationProblem>),

    /// A request that is malformed independent of any workflow definition.
    #[error("invalid input: {0}")]
    BadInput(String),

    /// The operation does not apply to the entity's current state
    /// (e.g. approving a run that is not waiting for approval).
    #[error("conflict: {0}")]
    Conflict(String),

    #[error("storage error: {0}")]
    Storage(#[from] StorageError),

    /// A persisted record could not be interpreted (schema drift, manual edits).
    #[error("corrupt automation record: {0}")]
    Corrupt(String),
}

impl AutomationError {
    pub(crate) fn not_found(entity: &'static str, id: impl ToString) -> Self {
        Self::NotFound {
            entity,
            id: id.to_string(),
        }
    }
}

fn summarize(problems: &[ValidationProblem]) -> String {
    problems
        .iter()
        .map(|p| format!("{}: {}", p.path, p.message))
        .collect::<Vec<_>>()
        .join("; ")
}

impl From<sqlx::Error> for AutomationError {
    fn from(e: sqlx::Error) -> Self {
        Self::Storage(StorageError::Sqlx(e))
    }
}

impl From<serde_json::Error> for AutomationError {
    fn from(e: serde_json::Error) -> Self {
        Self::Storage(StorageError::Json(e))
    }
}

impl From<AutomationError> for CoreError {
    fn from(e: AutomationError) -> Self {
        match e {
            AutomationError::NotFound { entity, id } => CoreError::NotFound { entity, id },
            AutomationError::Invalid(_) | AutomationError::BadInput(_) => {
                CoreError::Invalid(e.to_string())
            }
            AutomationError::Conflict(m) => CoreError::Conflict(m),
            AutomationError::Storage(s) => s.into(),
            AutomationError::Corrupt(m) => CoreError::Storage(m),
        }
    }
}

pub type AutomationResult<T> = Result<T, AutomationError>;
