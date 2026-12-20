//! Errors of the MCP client.

use aai_core::{CoreError, RiskLevel};
use aai_storage::StorageError;
use std::time::Duration;
use thiserror::Error;

/// A JSON-RPC error object received from a server. Its text is untrusted.
#[derive(Debug, Clone, PartialEq)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    pub data: Option<serde_json::Value>,
}

#[derive(Debug, Error)]
pub enum McpError {
    #[error("{entity} not found: {id}")]
    NotFound { entity: &'static str, id: String },

    #[error("invalid input: {0}")]
    Invalid(String),

    #[error("conflict: {0}")]
    Conflict(String),

    /// The caller is outside the server's access scope.
    #[error("not permitted: {0}")]
    ScopeDenied(String),

    #[error("MCP server {0} is disabled")]
    ServerDisabled(String),

    /// The user has not enabled this tool.
    #[error("tool {0} is disabled")]
    ToolDisabled(String),

    /// The tool has never been reviewed and approved by the user.
    #[error("tool {0} has not been reviewed")]
    ToolNotApproved(String),

    /// The server changed the tool's definition after the user approved it.
    #[error("tool {0} changed after it was approved and must be reviewed again")]
    ToolDefinitionChanged(String),

    /// The server no longer advertises the tool.
    #[error("tool {0} is no longer offered by its server")]
    ToolUnavailable(String),

    /// A call on behalf of an AI employee, to a server whose current tool
    /// list the owner has not approved for employees (never approved, or the
    /// server's tools changed since).
    #[error("MCP server {0} is not approved for AI employees in its current form")]
    WorkforceNotApproved(String),

    /// Starting a local program needs the user's approval of this exact launch spec.
    #[error(
        "starting MCP server {server} requires approval of its launch command (spec {spec_hash})"
    )]
    LaunchApprovalRequired { server: String, spec_hash: String },

    /// The call needs a human approval bound to `args_digest`.
    #[error("calling {tool} requires approval")]
    ApprovalRequired {
        tool: String,
        risk: RiskLevel,
        args_digest: String,
    },

    #[error("secret {0} is not available")]
    SecretMissing(String),

    #[error("credential store error: {0}")]
    Secret(String),

    #[error("failed to start MCP server: {0}")]
    Spawn(String),

    #[error("transport error: {0}")]
    Transport(String),

    #[error("connection to the MCP server closed: {0}")]
    ConnectionClosed(String),

    #[error("{method} timed out after {after:?}")]
    Timeout { method: String, after: Duration },

    #[error("cancelled")]
    Cancelled,

    /// The server broke the protocol (malformed or unexpected message).
    #[error("protocol violation: {0}")]
    Protocol(String),

    /// The server answered with a JSON-RPC error.
    #[error("server error {}: {}", .0.code, .0.message)]
    Rpc(RpcError),

    #[error("message exceeds the {limit} byte limit")]
    MessageTooLarge { limit: usize },

    #[error("no mutually supported protocol revision (server offers {offered:?})")]
    UnsupportedVersion { offered: Vec<String> },

    /// HTTP 401/403: missing, wrong or insufficient credentials.
    #[error("the MCP server rejected the credentials (HTTP {status})")]
    Auth { status: u16 },

    /// The owner has to sign in to the server with the browser (again).
    #[error("sign in to this MCP server again")]
    SignInNeeded,

    /// A browser sign-in or its renewal did not work.
    #[error("sign-in: {0}")]
    SignIn(String),

    #[error("HTTP {status}: {detail}")]
    Http { status: u16, detail: String },

    /// A legacy HTTP session was terminated by the server (HTTP 404).
    #[error("the MCP session expired")]
    SessionExpired,

    /// The server asked for mid-call user input (`input_required`), which this client does not provide.
    #[error("the server requested additional input, which is not supported")]
    InputRequired,

    /// The server keeps failing to start; retry after the delay.
    #[error("MCP server is restarting after repeated failures; retry in {retry_after:?}")]
    Backoff { retry_after: Duration },

    #[error(transparent)]
    Storage(#[from] StorageError),
}

impl McpError {
    pub(crate) fn not_found(entity: &'static str, id: impl ToString) -> Self {
        Self::NotFound {
            entity,
            id: id.to_string(),
        }
    }

    /// Short stable label used as the audit outcome detail.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::NotFound { .. } => "not_found",
            Self::Invalid(_) => "invalid",
            Self::Conflict(_) => "conflict",
            Self::ScopeDenied(_) => "scope_denied",
            Self::ServerDisabled(_) => "server_disabled",
            Self::ToolDisabled(_) => "tool_disabled",
            Self::ToolNotApproved(_) => "tool_not_approved",
            Self::ToolDefinitionChanged(_) => "tool_definition_changed",
            Self::ToolUnavailable(_) => "tool_unavailable",
            Self::WorkforceNotApproved(_) => "workforce_not_approved",
            Self::LaunchApprovalRequired { .. } => "launch_approval_required",
            Self::ApprovalRequired { .. } => "approval_required",
            Self::SecretMissing(_) => "secret_missing",
            Self::Secret(_) => "secret_store",
            Self::Spawn(_) => "spawn",
            Self::Transport(_) => "transport",
            Self::ConnectionClosed(_) => "connection_closed",
            Self::Timeout { .. } => "timeout",
            Self::Cancelled => "cancelled",
            Self::Protocol(_) => "protocol",
            Self::Rpc(_) => "rpc",
            Self::MessageTooLarge { .. } => "message_too_large",
            Self::UnsupportedVersion { .. } => "unsupported_version",
            Self::Auth { .. } => "auth",
            Self::SignInNeeded => "sign_in_needed",
            Self::SignIn(_) => "sign_in",
            Self::Http { .. } => "http",
            Self::SessionExpired => "session_expired",
            Self::InputRequired => "input_required",
            Self::Backoff { .. } => "backoff",
            Self::Storage(_) => "storage",
        }
    }
}

/// What kind of failure an [`McpError`] is, for callers that must react
/// differently to a refusal, a bad request, a slow server and a broken one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorClass {
    /// Refused by AmericanAI's own rules before reaching the server (policy,
    /// scope, review state, approvals). Retrying will not help.
    Refused,
    /// The request itself is malformed (arguments, ids).
    InvalidRequest,
    /// The call took too long.
    Timeout,
    /// The call was cancelled by the caller.
    Cancelled,
    /// The server could not be reached, started or authenticated against.
    Unavailable,
    /// The server answered, but with an error or something that breaks the protocol.
    ServerFault,
    /// A local fault (database, credential store).
    Internal,
}

impl McpError {
    /// Classify the error. Server-supplied text inside it stays untrusted.
    pub fn class(&self) -> ErrorClass {
        match self {
            Self::ScopeDenied(_)
            | Self::ServerDisabled(_)
            | Self::ToolDisabled(_)
            | Self::ToolNotApproved(_)
            | Self::ToolDefinitionChanged(_)
            | Self::ToolUnavailable(_)
            | Self::WorkforceNotApproved(_)
            | Self::LaunchApprovalRequired { .. }
            | Self::ApprovalRequired { .. } => ErrorClass::Refused,
            Self::NotFound { .. } | Self::Invalid(_) | Self::Conflict(_) => {
                ErrorClass::InvalidRequest
            }
            Self::Timeout { .. } => ErrorClass::Timeout,
            Self::Cancelled => ErrorClass::Cancelled,
            Self::Spawn(_)
            | Self::Transport(_)
            | Self::ConnectionClosed(_)
            | Self::Auth { .. }
            | Self::SignInNeeded
            | Self::SignIn(_)
            | Self::SessionExpired
            | Self::Backoff { .. }
            | Self::UnsupportedVersion { .. }
            | Self::SecretMissing(_) => ErrorClass::Unavailable,
            Self::Protocol(_)
            | Self::Rpc(_)
            | Self::MessageTooLarge { .. }
            | Self::Http { .. }
            | Self::InputRequired => ErrorClass::ServerFault,
            Self::Secret(_) | Self::Storage(_) => ErrorClass::Internal,
        }
    }
}

impl From<sqlx::Error> for McpError {
    fn from(e: sqlx::Error) -> Self {
        Self::Storage(StorageError::Sqlx(e))
    }
}

impl From<McpError> for CoreError {
    fn from(e: McpError) -> Self {
        let text = e.to_string();
        match e {
            McpError::NotFound { entity, id } => CoreError::NotFound { entity, id },
            McpError::Invalid(_) => CoreError::Invalid(text),
            McpError::Conflict(_) => CoreError::Conflict(text),
            McpError::ScopeDenied(_)
            | McpError::ServerDisabled(_)
            | McpError::ToolDisabled(_)
            | McpError::ToolNotApproved(_)
            | McpError::ToolDefinitionChanged(_)
            | McpError::WorkforceNotApproved(_)
            | McpError::SignInNeeded
            | McpError::Auth { .. } => CoreError::PermissionDenied(text),
            McpError::LaunchApprovalRequired { .. } | McpError::ApprovalRequired { .. } => {
                CoreError::ApprovalRequired(text)
            }
            McpError::Storage(inner) => inner.into(),
            McpError::Secret(_) | McpError::SecretMissing(_) => CoreError::Internal(text),
            McpError::ToolUnavailable(_)
            | McpError::Spawn(_)
            | McpError::Transport(_)
            | McpError::SignIn(_)
            | McpError::ConnectionClosed(_)
            | McpError::Timeout { .. }
            | McpError::Cancelled
            | McpError::Protocol(_)
            | McpError::Rpc(_)
            | McpError::MessageTooLarge { .. }
            | McpError::UnsupportedVersion { .. }
            | McpError::Http { .. }
            | McpError::SessionExpired
            | McpError::InputRequired
            | McpError::Backoff { .. } => CoreError::Provider(text),
        }
    }
}

pub type McpResult<T> = Result<T, McpError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_map_onto_core_codes() {
        let cases: Vec<(McpError, &str)> = vec![
            (McpError::not_found("mcp server", "x"), "not_found"),
            (McpError::Invalid("x".into()), "invalid"),
            (McpError::ToolDisabled("t".into()), "permission_denied"),
            (
                McpError::ToolDefinitionChanged("t".into()),
                "permission_denied",
            ),
            (
                McpError::LaunchApprovalRequired {
                    server: "s".into(),
                    spec_hash: "h".into(),
                },
                "approval_required",
            ),
            (
                McpError::ApprovalRequired {
                    tool: "t".into(),
                    risk: RiskLevel::High,
                    args_digest: "d".into(),
                },
                "approval_required",
            ),
            (
                McpError::Timeout {
                    method: "tools/call".into(),
                    after: Duration::from_secs(1),
                },
                "provider",
            ),
            (
                McpError::Storage(StorageError::Corrupt("c".into())),
                "storage",
            ),
        ];
        for (error, code) in cases {
            assert_eq!(CoreError::from(error).code(), code);
        }
    }
}
