//! AmericanAI external agent runtime.
//!
//! Some coding agents are only legitimately usable through the vendor's own
//! official CLI (Claude Code, Gemini CLI, ...), often signed in with the
//! owner's subscription. This crate runs such a CLI as a worker for one
//! employee, inside that employee's git worktree:
//!
//! * [`ExternalAgentSpec`]: owner-configured data (never model-generated):
//!   executable, fixed argument template, output format, env allowlist,
//!   timeout, output cap, and the auth modes the vendor's terms allow.
//! * [`launch`]: no shell, cleared environment, prompt in a file, stdin
//!   closed or the prompt file, bounded output, timeout, and on Windows a Job
//!   Object so cancel / emergency stop kills the whole process tree.
//! * [`acp`]: agents that speak the open Agent Client Protocol; their
//!   permission requests go to a person and are never accepted automatically.
//! * [`parse`]: output into neutral [`AgentEvent`]s; untrusted, fenced before
//!   any model sees it, never executed.
//! * [`policy`]: permission, first-use owner approval, company approval
//!   policy, stop/pause, checked before every launch.
//! * [`diff`]: after the run, git's view of the worktree is the change set,
//!   so the normal review gate applies.
//! * [`chat`]: one chat answer from the owner's own Claude Code, started with
//!   no tools in an empty folder.
//! * [`connect`]: installed? version? signed in? and the vendor's own login
//!   window. Never installs anything; never reads vendor credential files.
//!
//! **Trust boundary.** The vendor CLI's internal tools (its file edits and
//! shell commands) run outside AmericanAI's per-tool gatekeeper. The
//! boundaries are the worktree as working directory, the owner's approval to
//! launch, the CLI's own limits where it has them ([`files`]), the Job Object,
//! and review of the resulting diff. See README.md.

// A test-profile build changes where secrets go and what the app may find;
// it is for debug builds only and must never reach a release.
#[cfg(all(feature = "test-profile", not(debug_assertions)))]
compile_error!("test-profile is for debug builds only; a release must never contain it");

pub mod accounts;
pub mod acp;
pub mod argcheck;
pub mod auth;
pub mod chat;
pub mod connect;
pub mod diff;
pub mod effort;
pub mod env;
pub mod error;
pub mod files;
mod job;
pub mod launch;
pub mod parse;
pub mod paths;
pub mod policy;
pub mod presets;
mod report;
pub mod runner;
pub mod signin;
pub mod spec;
pub mod store;
pub mod terminal;

pub use acp::{PermissionAnswer, PermissionAsk, PermissionBroker};
pub use auth::{Allowance, ApiKeyConfig, AuthConfig, AuthMode, LoginCommand, StatusCheck};
pub use connect::{ConnectionStatus, Detection, connection_status, detect, interpret_status};
pub use diff::{
    ChangeSet, ChangedFile, REPO_CONFIG_PATHS, change_set, is_agent_file, is_repo_config_path,
};
pub use env::{VENDOR_KEY_VARS, build_env};
pub use error::{ExtAgentError, ExtResult};
pub use files::{CLAUDE_MIN_VERSION, FileWork, PERM_CHANGE_FILES, file_work};
pub use launch::{
    ExitKind, LaunchOutcome, LaunchPlan, LineWatch, StdinSource, launch, launch_watched,
};
pub use parse::{
    AgentEvent, LimitNotice, MAX_MODEL_NAME, MAX_RUN_ESTIMATE_USD, ModelTokens, Usage, UsageWindow,
    fence_for_model, merge_models, parse_output, sane_estimate, usage_windows,
};
pub use paths::{PRIVATE_DIR, PromptFile, Worktree, locate_cli, resolve_executable};
pub use policy::{
    LAUNCH_RISK, LaunchContext, LaunchDecision, LaunchGate, NOT_TRUSTED, OwnFolder,
    PERM_EXTERNAL_AGENT, SpendCheck, check_launch, run_token_ceiling,
};
pub use runner::{
    Denial, EnvSource, ExternalAgentRunner, ExternalRunReport, Handover, RunOutcome, RunRequest,
};
pub use spec::{
    API_KEY_EXPOSURE_WARNING, CUSTOM_CLI_WARNING, ExternalAgentSpec, OutputFormat, PromptDelivery,
    RunStyle,
};
pub use store::{ApprovalRecord, ApprovalScope, ApprovalState, ExtAgentStore, StoredSpec};
pub use terminal::{TerminalHandle, open_in_terminal, open_login_window};
pub use tokio_util::sync::CancellationToken;
