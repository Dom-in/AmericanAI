//! The planner's error type and its mapping onto [`CoreError`].

use crate::validate::ValidationIssue;
use aai_core::CoreError;
use aai_storage::StorageError;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum PlannerError {
    /// A collaborator the operation needs was never supplied. There is no
    /// built-in substitute: without a model the planner does not plan.
    #[error(
        "the planner has no {0} configured; supply one with PlannerService::{1} before calling this"
    )]
    NotConfigured(&'static str, &'static str),

    #[error("{entity} not found: {id}")]
    NotFound { entity: &'static str, id: String },

    #[error("invalid input: {0}")]
    Invalid(String),

    /// The session or replan is not in a status that allows the operation.
    #[error("cannot {action}: {subject} is {status}")]
    InvalidState {
        action: &'static str,
        subject: String,
        status: String,
    },

    /// Approval by the owner is required and the approver is not the owner,
    /// or something was applied before it was approved.
    #[error("approval required: {0}")]
    ApprovalRequired(String),

    /// A plan or replan supplied by a caller failed deterministic validation.
    #[error("validation failed: {}", render_issues(.0))]
    Validation(Vec<ValidationIssue>),

    /// The task has been re-planned as often as the configured bound allows.
    #[error(
        "task {task} has already been re-planned {count} time(s) (limit {limit}); escalate it to the owner instead of re-planning again"
    )]
    ReplanLimit {
        task: String,
        count: u32,
        limit: u32,
    },

    /// What was created earlier no longer matches what the sink reports.
    #[error("apply is inconsistent: {0}")]
    ApplyInconsistent(String),

    #[error("planner model failed: {0}")]
    Model(String),

    #[error("company view failed: {0}")]
    View(String),

    #[error("plan sink failed: {0}")]
    Sink(String),

    #[error(transparent)]
    Storage(#[from] StorageError),
}

fn render_issues(issues: &[ValidationIssue]) -> String {
    issues
        .iter()
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join("; ")
}

impl From<sqlx::Error> for PlannerError {
    fn from(e: sqlx::Error) -> Self {
        Self::Storage(StorageError::Sqlx(e))
    }
}

impl From<serde_json::Error> for PlannerError {
    fn from(e: serde_json::Error) -> Self {
        Self::Storage(StorageError::Json(e))
    }
}

impl From<PlannerError> for CoreError {
    fn from(e: PlannerError) -> Self {
        match e {
            PlannerError::NotFound { entity, id } => CoreError::NotFound { entity, id },
            PlannerError::Invalid(_) | PlannerError::Validation(_) => {
                CoreError::Invalid(e.to_string())
            }
            PlannerError::InvalidState { .. }
            | PlannerError::ReplanLimit { .. }
            | PlannerError::ApplyInconsistent(_) => CoreError::Conflict(e.to_string()),
            PlannerError::ApprovalRequired(m) => CoreError::ApprovalRequired(m),
            PlannerError::Model(_) => CoreError::Provider(e.to_string()),
            PlannerError::NotConfigured(..) | PlannerError::View(_) | PlannerError::Sink(_) => {
                CoreError::Internal(e.to_string())
            }
            PlannerError::Storage(s) => s.into(),
        }
    }
}

pub type PlannerResult<T> = Result<T, PlannerError>;
