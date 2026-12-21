//! Tool system errors.

use aai_core::CoreError;
use aai_storage::StorageError;
use std::time::Duration;
use thiserror::Error;

/// Everything that can go wrong between a model asking for a tool and the tool
/// finishing. The gatekeeper converts these into error [`crate::ToolResult`]s;
/// they never propagate as panics.
#[derive(Debug, Error)]
pub enum ToolError {
    #[error("unknown tool: {0}")]
    UnknownTool(String),

    #[error("permission denied: tool {tool} requires permission {permission}")]
    PermissionDenied { tool: String, permission: String },

    #[error("invalid arguments: {0}")]
    InvalidArguments(String),

    /// Blocked by policy in code: emergency stop, command deny list, etc.
    #[error("denied by policy: {0}")]
    PolicyDenied(String),

    /// A person has to approve this first, and the call cannot wait for that.
    #[error("a person has to approve this each time: {0}")]
    NeedsApproval(String),

    /// The approval request is not in a state that allows the operation.
    #[error("approval state error: {0}")]
    ApprovalState(String),

    #[error("{entity} not found: {id}")]
    NotFound { entity: &'static str, id: String },

    /// The path does not stay inside the workspace sandbox.
    #[error("path rejected: {path:?}: {reason}")]
    PathRejected { path: String, reason: String },

    /// The path is inside the workspace but on the sensitive-file deny list.
    #[error("sensitive path {path:?} requires permission {permission}")]
    SensitivePath { path: String, permission: String },

    #[error("blocked network address: {0}")]
    BlockedAddress(String),

    /// The host is outside the network allowlist of the run's third-party packages.
    #[error("network host {host} is not allowed: {reason}")]
    NetworkNotDeclared { host: String, reason: String },

    #[error("network error: {0}")]
    Network(String),

    #[error("io error: {0}")]
    Io(String),

    #[error("timed out after {0:?}")]
    Timeout(Duration),

    /// A child process exceeded its time limit; its whole process tree was killed.
    #[error("command timed out after {after:?} and its process tree was killed{}", partial_suffix(.partial_output))]
    ProcessTimeout {
        after: Duration,
        partial_output: String,
    },

    #[error("cancelled")]
    Cancelled,

    /// The tool ran and failed for a domain reason (no match, command missing, ...).
    #[error("{0}")]
    Execution(String),

    #[error("tool registration error: {0}")]
    Registration(String),

    #[error("tool panicked: {0}")]
    Panicked(String),

    #[error(transparent)]
    Storage(#[from] StorageError),
}

impl ToolError {
    /// Stable machine-readable code, stored in the audit log and shown to agents.
    pub fn code(&self) -> &'static str {
        match self {
            Self::UnknownTool(_) => "unknown_tool",
            Self::PermissionDenied { .. } => "permission_denied",
            Self::InvalidArguments(_) => "invalid_arguments",
            Self::PolicyDenied(_) => "policy_denied",
            Self::NeedsApproval(_) => "needs_approval",
            Self::ApprovalState(_) => "approval_state",
            Self::NotFound { .. } => "not_found",
            Self::PathRejected { .. } => "path_rejected",
            Self::SensitivePath { .. } => "sensitive_path",
            Self::BlockedAddress(_) => "blocked_address",
            Self::NetworkNotDeclared { .. } => "network_not_declared",
            Self::Network(_) => "network",
            Self::Io(_) => "io",
            Self::Timeout(_) | Self::ProcessTimeout { .. } => "timeout",
            Self::Cancelled => "cancelled",
            Self::Execution(_) => "execution",
            Self::Registration(_) => "registration",
            Self::Panicked(_) => "panicked",
            Self::Storage(_) => "storage",
        }
    }

    pub(crate) fn io(context: impl std::fmt::Display, e: std::io::Error) -> Self {
        Self::Io(format!("{context}: {e}"))
    }

    pub(crate) fn rejected(path: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::PathRejected {
            path: path.into(),
            reason: reason.into(),
        }
    }
}

impl From<sqlx::Error> for ToolError {
    fn from(e: sqlx::Error) -> Self {
        Self::Storage(StorageError::Sqlx(e))
    }
}

impl From<serde_json::Error> for ToolError {
    fn from(e: serde_json::Error) -> Self {
        Self::Storage(StorageError::Json(e))
    }
}

impl From<ToolError> for CoreError {
    fn from(e: ToolError) -> Self {
        match e {
            ToolError::UnknownTool(name) => CoreError::not_found("tool", name),
            ToolError::NotFound { entity, id } => CoreError::NotFound { entity, id },
            ToolError::PermissionDenied { .. }
            | ToolError::PolicyDenied(_)
            | ToolError::NeedsApproval(_)
            | ToolError::PathRejected { .. }
            | ToolError::SensitivePath { .. }
            | ToolError::BlockedAddress(_)
            | ToolError::NetworkNotDeclared { .. } => CoreError::PermissionDenied(e.to_string()),
            ToolError::InvalidArguments(_) | ToolError::Registration(_) => {
                CoreError::Invalid(e.to_string())
            }
            ToolError::ApprovalState(_) => CoreError::Conflict(e.to_string()),
            ToolError::Storage(s) => s.into(),
            ToolError::Network(_)
            | ToolError::Io(_)
            | ToolError::Timeout(_)
            | ToolError::ProcessTimeout { .. }
            | ToolError::Cancelled
            | ToolError::Execution(_)
            | ToolError::Panicked(_) => CoreError::Internal(e.to_string()),
        }
    }
}

fn partial_suffix(partial: &str) -> String {
    if partial.is_empty() {
        String::new()
    } else {
        format!(". Output before the kill:\n{partial}")
    }
}

pub type ToolResultOf<T> = Result<T, ToolError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_into_core_error_with_matching_codes() {
        let cases: Vec<(ToolError, &str)> = vec![
            (ToolError::UnknownTool("x".into()), "not_found"),
            (
                ToolError::PermissionDenied {
                    tool: "t".into(),
                    permission: "p".into(),
                },
                "permission_denied",
            ),
            (ToolError::rejected("../x", "escape"), "permission_denied"),
            (
                ToolError::NetworkNotDeclared {
                    host: "evil.example".into(),
                    reason: "not declared".into(),
                },
                "permission_denied",
            ),
            (ToolError::InvalidArguments("bad".into()), "invalid"),
            (ToolError::ApprovalState("used".into()), "conflict"),
            (
                ToolError::Storage(StorageError::Corrupt("x".into())),
                "storage",
            ),
            (ToolError::Timeout(Duration::from_secs(1)), "internal"),
        ];
        for (err, code) in cases {
            assert_eq!(CoreError::from(err).code(), code);
        }
    }
}
