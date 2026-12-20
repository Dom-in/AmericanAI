//! Errors of the external agent runtime.

use aai_core::CoreError;
use aai_storage::StorageError;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ExtAgentError {
    /// The owner's spec is malformed or unsafe; the message says what to fix.
    #[error("invalid external agent spec: {0}")]
    InvalidSpec(String),

    /// The configured CLI could not be found. Nothing is ever installed.
    #[error("{name} is not installed (looked for {looked_for})")]
    CliMissing { name: String, looked_for: String },

    /// A path is outside the employee's worktree, or the worktree itself is
    /// outside the company's worktree folder.
    #[error("path refused: {path}: {reason}")]
    PathRefused { path: String, reason: String },

    /// The vendor's terms (as declared in the spec) do not allow this auth mode.
    #[error("{mode} is not allowed for {agent}: {reason}")]
    AuthNotAllowed {
        agent: String,
        mode: &'static str,
        reason: String,
    },

    /// The selected auth mode cannot work as configured (no key stored, no
    /// login command, ...).
    #[error("authentication not ready: {0}")]
    AuthNotReady(String),

    /// Launch refused by policy: emergency stop, pause, missing permission.
    #[error("denied by policy: {0}")]
    PolicyDenied(String),

    #[error("failed to start {program}: {message}")]
    Spawn { program: String, message: String },

    #[error("process control failed: {0}")]
    ProcessControl(String),

    #[error("cancelled; the process tree was killed")]
    Cancelled,

    #[error("io error while {context}: {source}")]
    Io {
        context: String,
        #[source]
        source: std::io::Error,
    },

    #[error("credential store error: {0}")]
    Secret(String),

    #[error("{entity} not found: {id}")]
    NotFound { entity: &'static str, id: String },

    #[error("conflict: {0}")]
    Conflict(String),

    #[error(transparent)]
    Storage(#[from] StorageError),
}

impl ExtAgentError {
    pub fn io(context: impl Into<String>, source: std::io::Error) -> Self {
        Self::Io {
            context: context.into(),
            source,
        }
    }

    pub fn refused(path: impl AsRef<std::path::Path>, reason: impl Into<String>) -> Self {
        Self::PathRefused {
            path: path.as_ref().display().to_string(),
            reason: reason.into(),
        }
    }
}

impl From<sqlx::Error> for ExtAgentError {
    fn from(e: sqlx::Error) -> Self {
        Self::Storage(e.into())
    }
}

impl From<serde_json::Error> for ExtAgentError {
    fn from(e: serde_json::Error) -> Self {
        Self::Storage(e.into())
    }
}

impl From<ExtAgentError> for CoreError {
    fn from(e: ExtAgentError) -> Self {
        match e {
            ExtAgentError::Storage(s) => s.into(),
            ExtAgentError::NotFound { entity, id } => CoreError::not_found(entity, id),
            ExtAgentError::Conflict(m) => CoreError::Conflict(m),
            ExtAgentError::InvalidSpec(m) => CoreError::Invalid(m),
            // Refusals and setup problems the owner can act on are not internal faults.
            e @ (ExtAgentError::PolicyDenied(_) | ExtAgentError::AuthNotAllowed { .. }) => {
                CoreError::PermissionDenied(e.to_string())
            }
            e @ (ExtAgentError::CliMissing { .. }
            | ExtAgentError::AuthNotReady(_)
            | ExtAgentError::PathRefused { .. }) => CoreError::Invalid(e.to_string()),
            other => CoreError::Internal(other.to_string()),
        }
    }
}

pub type ExtResult<T> = Result<T, ExtAgentError>;
