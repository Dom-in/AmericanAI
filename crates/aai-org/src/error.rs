//! Errors of the organisation subsystem.

use crate::model::EmploymentStatus;
use aai_core::id::{CompanyId, DepartmentId, EmployeeId};
use aai_core::{CoreError, Refusal, RefusalCode};
use aai_storage::StorageError;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum OrgError {
    #[error("company not found: {0}")]
    CompanyNotFound(CompanyId),

    #[error("department not found: {0}")]
    DepartmentNotFound(DepartmentId),

    #[error("employee not found: {0}")]
    EmployeeNotFound(EmployeeId),

    #[error("company template not found: {0}")]
    TemplateNotFound(String),

    /// The input itself is malformed or breaks a structural rule.
    #[error("{0}")]
    Invalid(String),

    /// The input is well-formed but clashes with the current state.
    #[error("{0}")]
    Conflict(String),

    /// A limit configured in the company's policy would be exceeded.
    #[error("company policy limit reached: {0}")]
    PolicyLimit(String),

    /// Making `manager` the manager of `employee` would create a reporting loop.
    /// The message names both by display name; the ids are kept for logs.
    #[error(
        "{manager_name} cannot manage {employee_name}: it would create a cycle in the chain of command"
    )]
    HierarchyCycle {
        employee: EmployeeId,
        manager: EmployeeId,
        employee_name: String,
        manager_name: String,
    },

    #[error("cannot change status from {from} to {to}: {reason}")]
    InvalidTransition {
        from: EmploymentStatus,
        to: EmploymentStatus,
        reason: String,
    },

    #[error("{0}")]
    PermissionDenied(String),

    #[error("{0}")]
    ApprovalRequired(String),

    #[error(transparent)]
    Storage(#[from] StorageError),
}

pub type OrgResult<T> = Result<T, OrgError>;

impl From<sqlx::Error> for OrgError {
    fn from(e: sqlx::Error) -> Self {
        Self::Storage(StorageError::Sqlx(e))
    }
}

impl From<serde_json::Error> for OrgError {
    fn from(e: serde_json::Error) -> Self {
        Self::Storage(StorageError::Json(e))
    }
}

impl From<OrgError> for CoreError {
    fn from(e: OrgError) -> Self {
        match e {
            OrgError::CompanyNotFound(id) => CoreError::not_found("company", id),
            OrgError::DepartmentNotFound(id) => CoreError::not_found("department", id),
            OrgError::EmployeeNotFound(id) => CoreError::not_found("employee", id),
            OrgError::TemplateNotFound(id) => CoreError::not_found("company template", id),
            OrgError::Invalid(_) | OrgError::HierarchyCycle { .. } => {
                CoreError::Invalid(e.to_string())
            }
            OrgError::Conflict(_) | OrgError::InvalidTransition { .. } => {
                CoreError::Conflict(e.to_string())
            }
            OrgError::PolicyLimit(_) => {
                Refusal::new(RefusalCode::HeadcountLimit, e.to_string()).into()
            }
            OrgError::PermissionDenied(m) => CoreError::PermissionDenied(m),
            OrgError::ApprovalRequired(m) => CoreError::ApprovalRequired(m),
            OrgError::Storage(s) => s.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_onto_core_error_codes() {
        let cases: Vec<(OrgError, &str)> = vec![
            (OrgError::CompanyNotFound(CompanyId::new()), "not_found"),
            (
                OrgError::DepartmentNotFound(DepartmentId::new()),
                "not_found",
            ),
            (OrgError::EmployeeNotFound(EmployeeId::new()), "not_found"),
            (OrgError::TemplateNotFound("x".into()), "not_found"),
            (OrgError::Invalid("x".into()), "invalid"),
            (
                OrgError::HierarchyCycle {
                    employee: EmployeeId::new(),
                    manager: EmployeeId::new(),
                    employee_name: "A".into(),
                    manager_name: "B".into(),
                },
                "invalid",
            ),
            (OrgError::Conflict("x".into()), "conflict"),
            (OrgError::PolicyLimit("x".into()), "conflict"),
            (
                OrgError::InvalidTransition {
                    from: EmploymentStatus::Retired,
                    to: EmploymentStatus::Available,
                    reason: "x".into(),
                },
                "conflict",
            ),
            (OrgError::PermissionDenied("x".into()), "permission_denied"),
            (OrgError::ApprovalRequired("x".into()), "approval_required"),
            (
                OrgError::Storage(StorageError::Corrupt("x".into())),
                "storage",
            ),
        ];
        for (err, code) in cases {
            let shown = err.to_string();
            assert_eq!(CoreError::from(err).code(), code, "{shown}");
        }
    }
}
