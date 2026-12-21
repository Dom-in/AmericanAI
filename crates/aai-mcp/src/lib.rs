//! AmericanAI's Model Context Protocol client.
//!
//! MCP is how users plug external tool servers (filesystem, GitHub, browsers,
//! databases, anything) into AmericanAI. This crate connects to those servers
//! over stdio and Streamable HTTP and makes their tools available to AI
//! employees, under AmericanAI's own rules:
//!
//! * **Servers are untrusted.** Tool names, descriptions, schemas and results
//!   are third-party input. They are stored, sanitised, size-limited and
//!   marked as untrusted; nothing a server says about itself grants anything.
//! * **The user decides.** Every tool starts disabled and High risk. A tool
//!   is usable only after the user approved its exact definition; if the
//!   server later changes the definition, the tool is blocked again.
//! * **Running a local server is itself a decision.** A stdio server is a
//!   program on the user's machine; it starts only after the user approved
//!   its exact command line, with a minimal environment, inside a Job Object
//!   so nothing it spawns can outlive the application.
//!
//! [`McpManager`] is the entry point. See the crate README for the protocol
//! revisions supported and what was verified.

pub mod client;
pub mod config;
pub mod error;
mod fence;
pub mod hash;
pub mod import;
pub mod manager;
pub mod model_view;
pub mod namespace;
pub mod oauth;
pub mod policy;
pub mod protocol;
pub mod result;
pub mod sanitize;
pub mod secrets;
pub mod store;
pub mod transport;

pub use aai_gateway::types::ToolSpec;
pub use config::{
    AccessScope, CallScope, EnvInherit, HttpAuth, HttpConfig, McpServer, McpServerId,
    McpServerPatch, McpTransport, NewMcpServer, StdioConfig, TrustLevel,
};
pub use error::{ErrorClass, McpError, McpResult, RpcError};
pub use import::{ImportOptions, ImportedSecret, RequiredSecret, SecretValue};
pub use manager::{
    CallApproval, CallGate, CallPreview, CallRequest, ConnectionState, ImportReport, LaunchStatus,
    McpConfig, McpManager, McpToolInfo, ServerStatus, ToolSyncReport, WorkforceApproval,
    WorkforceServer, WorkforceState, WorkforceTool,
};
pub use model_view::{ModelToolView, TokenCaps, TokenCapsOverride, TokenSettings};
pub use oauth::{
    OwnClient, SignInPlan, SignInRequest, SignInState, SignInStatus, SignOutReport, TokenRevocation,
};
pub use policy::{
    ApprovalState, ServerHints, SideEffectClass, ToolPolicy, ToolPolicyDefaults, ToolPolicyPatch,
};
pub use protocol::types::{Implementation, Progress, RejectedTool, ResourceInfo};
pub use protocol::version::Era;
pub use result::{McpToolResult, ResultLimits, UntrustedContent};
pub use secrets::{MemorySecrets, SecretLookup, SecretRef, SecretTemplate, TemplatePart};
pub use store::{CallOutcome, LaunchApproval, McpCallRecord, McpLogEntry};
pub use tokio_util::sync::CancellationToken;
