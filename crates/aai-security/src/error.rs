use crate::roles::Role;
use aai_core::CoreError;
use aai_storage::StorageError;
use chrono::{DateTime, Utc};
use thiserror::Error;

/// Errors of the security layer. Messages never contain secrets.
#[derive(Debug, Error)]
pub enum SecurityError {
    #[error("{entity} not found: {id}")]
    NotFound { entity: &'static str, id: String },

    #[error("invalid input: {0}")]
    Invalid(String),

    #[error("conflict: {0}")]
    Conflict(String),

    /// The actor is not allowed to do this.
    #[error("permission denied: {0}")]
    Denied(String),

    /// The actor may not do this alone; someone holding `by` (or higher) must.
    #[error("requires approval by {by}: {action}")]
    RequiresApproval { by: Role, action: String },

    /// The session must re-enter its password before this action.
    #[error("re-authentication required")]
    RequiresReauth,

    /// Wrong password, PIN or recovery code, or no such user. Deliberately
    /// does not say which.
    #[error("invalid credentials")]
    InvalidCredentials,

    #[error("too many failed attempts; locked until {until}")]
    LockedOut { until: DateTime<Utc> },

    /// The session token is unknown, expired or revoked.
    #[error("session is not valid: {0}")]
    SessionInvalid(String),

    /// The audit trail failed verification or could not be extended safely.
    #[error("audit integrity: {0}")]
    AuditIntegrity(String),

    #[error("key store error: {0}")]
    KeyStore(String),

    #[error("cryptography error: {0}")]
    Crypto(String),

    #[error(transparent)]
    Storage(#[from] StorageError),

    #[error("internal error: {0}")]
    Internal(String),
}

pub type SecurityResult<T> = Result<T, SecurityError>;

impl SecurityError {
    pub(crate) fn not_found(entity: &'static str, id: impl ToString) -> Self {
        Self::NotFound {
            entity,
            id: id.to_string(),
        }
    }
}

impl From<sqlx::Error> for SecurityError {
    fn from(e: sqlx::Error) -> Self {
        Self::Storage(StorageError::Sqlx(e))
    }
}

impl From<serde_json::Error> for SecurityError {
    fn from(e: serde_json::Error) -> Self {
        Self::Storage(StorageError::Json(e))
    }
}

impl From<SecurityError> for CoreError {
    fn from(e: SecurityError) -> Self {
        match e {
            SecurityError::NotFound { entity, id } => CoreError::NotFound { entity, id },
            SecurityError::Invalid(m) => CoreError::Invalid(m),
            SecurityError::Conflict(m) => CoreError::Conflict(m),
            SecurityError::RequiresApproval { .. } => CoreError::ApprovalRequired(e.to_string()),
            SecurityError::Denied(_)
            | SecurityError::RequiresReauth
            | SecurityError::InvalidCredentials
            | SecurityError::LockedOut { .. }
            | SecurityError::SessionInvalid(_) => CoreError::PermissionDenied(e.to_string()),
            SecurityError::Storage(s) => s.into(),
            SecurityError::AuditIntegrity(_)
            | SecurityError::KeyStore(_)
            | SecurityError::Crypto(_)
            | SecurityError::Internal(_) => CoreError::Internal(e.to_string()),
        }
    }
}
