//! AmericanAI Universal Tool System.
//!
//! Tools are how AI employees do real work: read and change project files,
//! run builds, fetch documentation. This crate owns the registry of tools and,
//! more importantly, the *gatekeeper* in front of them. A model can request
//! any tool with any arguments; whether anything happens is decided here, in
//! code, outside the model:
//!
//! 1. the tool must exist,
//! 2. the employee must hold the tool's permission,
//! 3. the arguments must satisfy the tool's declared JSON schema,
//! 4. the company's [`aai_core::ApprovalPolicy`] (and the emergency stop)
//!    decides between deny, hold for human approval, and run,
//! 5. when the run carries third-party package content, the call's network
//!    destinations must be hosts those packages were granted ([`NetworkScope`]),
//! 6. a run is bounded by a timeout and confined to the project [`Workspace`],
//! 7. every attempt is written to the audit log.
//!
//! Entry points: build a [`ToolRegistry`], call [`register_builtins`], then
//! [`ToolRegistry::invoke`] with a [`ToolContext`]. Humans decide held calls
//! through [`ToolRegistry::approvals`]; an approved call is executed exactly
//! once with [`ToolRegistry::invoke_approved`].

pub mod approval;
pub mod audit;
pub mod builtin;
pub mod context;
pub mod descriptor;
pub mod destructive;
pub mod draft;
pub mod error;
pub mod fence;
pub mod grants;
pub mod netscope;
pub mod outgoing;
pub mod output;
pub mod process;
pub mod registry;
pub mod schema;
pub mod tool;
pub mod watch;
pub mod workspace;

pub use approval::{
    ApprovalEdit, ApprovalId, ApprovalRequest, ApprovalStatus, ApprovalStore, EditedCall,
    args_digest,
};
pub use audit::{AuditDecision, AuditLog, AuditOutcome, AuditRecord};
pub use builtin::shell_policy::destructive::extra::MAX_PATTERNS as MAX_GUARD_PATTERNS;
pub use builtin::shell_policy::destructive::{
    DestructiveKind, ExtraPattern, GuardExtras, PatternError, parse_patterns,
};
pub use builtin::{
    BuiltinConfig, CommandClass, ProgramRule, ProjectFacts, Routine, ShellPolicy, register_builtins,
};
pub use context::ToolContext;
pub use descriptor::{
    Effect, ExecEnvironment, PermissionSet, ResourceLimits, ToolDescriptor, perm,
};
pub use destructive::{Destructive, MAX_SNAPSHOT_FILES, UndoSnapshot};
pub use draft::{DraftField, draft_fields};
pub use error::ToolError;
pub use fence::{UNTRUSTED_TAG, defuse_tags, fence_untrusted};
pub use grants::{
    Attendance, CallStanding, GrantAction, GrantAnswer, GrantCall, GrantCheck, GrantRefusal,
};
pub use netscope::{NetTargets, NetworkScope, url_host};
pub use outgoing::{CredentialVault, MemoryVault, Outgoing, OutgoingHold, SECRET_KINDS};
pub use output::{InvocationId, ToolFailure, ToolOutput, ToolResult, ToolStatus};
pub use registry::{AskReason, HELD_BY_GUARD, Preview, PreviewAnswer, ToolRegistry};
pub use tokio_util::sync::CancellationToken;
pub use tool::{CallAssessment, Tool};
pub use watch::{CallWatch, Watched};
pub use workspace::{Access, ResolvedPath, Workspace};
