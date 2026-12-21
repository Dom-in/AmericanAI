//! Errors of the task engine.

use crate::graph::GraphError;
use crate::merge_gate::TaskPullRequest;
use crate::status::{ProjectStatus, TaskStatus};
use crate::verification::UnverifiedCriterion;
use aai_core::id::{EmployeeId, TaskId};
use aai_core::{CoreError, Refusal, RefusalCode};
use aai_storage::StorageError;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum TaskError {
    #[error("{entity} not found: {id}")]
    NotFound { entity: &'static str, id: String },

    #[error("invalid input: {0}")]
    Invalid(String),

    #[error("a task cannot move from {from} to {to}")]
    InvalidTransition { from: TaskStatus, to: TaskStatus },

    #[error("a project cannot move from {from} to {to}")]
    InvalidProjectTransition {
        from: ProjectStatus,
        to: ProjectStatus,
    },

    /// The task has dependencies that are not Completed.
    #[error("task {task} cannot become {to}: {} incomplete dependenc{}: {}", .blocking.len(), if .blocking.len() == 1 { "y" } else { "ies" }, join(.blocking))]
    DependenciesIncomplete {
        task: TaskId,
        to: TaskStatus,
        blocking: Vec<TaskId>,
    },

    /// Completion was requested without passing evidence for every acceptance criterion.
    #[error("task {task} cannot be completed: {} acceptance criteri{} not verified by passing evidence: {}", .unverified.len(), if .unverified.len() == 1 { "on is" } else { "a are" }, join(.unverified))]
    UnverifiedCriteria {
        task: TaskId,
        unverified: Vec<UnverifiedCriterion>,
    },

    /// A parent cannot complete while subtasks are neither Completed nor Cancelled.
    #[error("task {task} cannot be completed: {} subtask(s) still open: {}", .open.len(), join(.open))]
    OpenSubtasks { task: TaskId, open: Vec<TaskId> },

    /// The task's work is in a pull request that was not merged (as the
    /// hosting service reports it), and its project waits for the merge.
    #[error("the task can be done only after its pull request is merged: {}", join(.pull_requests))]
    PullRequestNotMerged {
        task: TaskId,
        pull_requests: Vec<TaskPullRequest>,
    },

    /// Adding the dependency would create a cycle. `path` starts and ends at the same task.
    #[error("dependency cycle: {rendered}")]
    DependencyCycle { path: Vec<TaskId>, rendered: String },

    #[error("cross-company reference: {0}")]
    CrossCompany(String),

    #[error("conflict: {0}")]
    Conflict(String),

    #[error(transparent)]
    Storage(#[from] StorageError),

    /// The application's `WorkforceView` failed.
    #[error("workforce lookup failed: {0}")]
    Workforce(String),

    /// A claim lost: the task is no longer free to be started by this employee.
    #[error("task {task} cannot be claimed by employee {employee}: {reason}")]
    ClaimRejected {
        task: TaskId,
        employee: EmployeeId,
        /// Who holds the task now, if anyone.
        holder: Option<EmployeeId>,
        status: TaskStatus,
        reason: String,
    },

    /// The actor lacks the organisational authority for the action.
    #[error("not authorised: {0}")]
    NotAuthorised(String),

    /// The task has been passed on as many times as its company allows. It
    /// was handed to the owner instead (see `TaskService::assign`).
    #[error(
        "task {task} was not passed on again: re-delegated {redelegations} time(s), the company's limit is {cap}; the owner decides who does it"
    )]
    DelegationCapped {
        task: TaskId,
        redelegations: u32,
        cap: u32,
    },

    /// The application's `AuthorityView` failed.
    #[error("authority lookup failed: {0}")]
    Authority(String),
}

fn join<T: std::fmt::Display>(items: &[T]) -> String {
    items
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

impl TaskError {
    pub(crate) fn not_found(entity: &'static str, id: impl ToString) -> Self {
        Self::NotFound {
            entity,
            id: id.to_string(),
        }
    }

    pub(crate) fn invalid(msg: impl Into<String>) -> Self {
        Self::Invalid(msg.into())
    }
}

impl From<sqlx::Error> for TaskError {
    fn from(e: sqlx::Error) -> Self {
        Self::Storage(StorageError::Sqlx(e))
    }
}

impl From<serde_json::Error> for TaskError {
    fn from(e: serde_json::Error) -> Self {
        Self::Storage(StorageError::Json(e))
    }
}

impl From<GraphError> for TaskError {
    fn from(e: GraphError) -> Self {
        match e {
            GraphError::UnknownTask(id) => Self::not_found("task", id),
            GraphError::Cycle { path } => {
                let rendered = join(&path).replace(", ", " -> ");
                Self::DependencyCycle { path, rendered }
            }
            GraphError::CrossCompany { task, depends_on } => Self::CrossCompany(format!(
                "task {task} and its dependency {depends_on} belong to different companies"
            )),
        }
    }
}

impl From<TaskError> for CoreError {
    fn from(e: TaskError) -> Self {
        let coded = |code, task: &TaskId, count: usize| {
            Refusal::new(code, e.to_string())
                .fact("count", count)
                .about("task", task)
                .into()
        };
        match &e {
            TaskError::DependenciesIncomplete { task, blocking, .. } => {
                return coded(RefusalCode::TaskWaits, task, blocking.len());
            }
            TaskError::UnverifiedCriteria { task, unverified } => {
                return coded(RefusalCode::TaskUnproven, task, unverified.len());
            }
            TaskError::OpenSubtasks { task, open } => {
                return coded(RefusalCode::SubtasksOpen, task, open.len());
            }
            TaskError::PullRequestNotMerged {
                task,
                pull_requests,
            } => return coded(RefusalCode::PullRequestOpen, task, pull_requests.len()),
            _ => {}
        }
        match e {
            TaskError::NotFound { entity, id } => CoreError::NotFound { entity, id },
            TaskError::Invalid(_) | TaskError::CrossCompany(_) => CoreError::Invalid(e.to_string()),
            TaskError::InvalidTransition { .. }
            | TaskError::InvalidProjectTransition { .. }
            | TaskError::DependenciesIncomplete { .. }
            | TaskError::UnverifiedCriteria { .. }
            | TaskError::OpenSubtasks { .. }
            | TaskError::PullRequestNotMerged { .. }
            | TaskError::DependencyCycle { .. }
            | TaskError::ClaimRejected { .. }
            | TaskError::DelegationCapped { .. }
            | TaskError::Conflict(_) => CoreError::Conflict(e.to_string()),
            TaskError::NotAuthorised(m) => CoreError::PermissionDenied(m),
            TaskError::Authority(m) => CoreError::Internal(format!("authority lookup failed: {m}")),
            TaskError::Storage(s) => s.into(),
            TaskError::Workforce(m) => CoreError::Internal(format!("workforce lookup failed: {m}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::verification::CriterionProblem;

    #[test]
    fn unverified_criteria_error_lists_each_criterion() {
        let e = TaskError::UnverifiedCriteria {
            task: TaskId::new(),
            unverified: vec![
                UnverifiedCriterion {
                    index: 0,
                    criterion: "tests pass".into(),
                    problem: CriterionProblem::NoEvidence,
                },
                UnverifiedCriterion {
                    index: 2,
                    criterion: "docs updated".into(),
                    problem: CriterionProblem::FailingEvidence,
                },
            ],
        };
        let msg = e.to_string();
        assert!(
            msg.contains("2 acceptance criteria are not verified"),
            "{msg}"
        );
        assert!(msg.contains("#0 \"tests pass\" (no evidence)"), "{msg}");
        assert!(
            msg.contains("#2 \"docs updated\" (failing evidence)"),
            "{msg}"
        );
        assert_eq!(CoreError::from(e).code(), "conflict");
    }

    #[test]
    fn core_error_mapping_preserves_category() {
        assert_eq!(
            CoreError::from(TaskError::not_found("task", "x")).code(),
            "not_found"
        );
        assert_eq!(CoreError::from(TaskError::invalid("bad")).code(), "invalid");
        assert_eq!(
            CoreError::from(TaskError::Storage(StorageError::Corrupt("x".into()))).code(),
            "storage"
        );
        let t = TaskError::InvalidTransition {
            from: TaskStatus::Completed,
            to: TaskStatus::Ready,
        };
        assert_eq!(t.to_string(), "a task cannot move from completed to ready");
        assert_eq!(CoreError::from(t).code(), "conflict");
    }
}
