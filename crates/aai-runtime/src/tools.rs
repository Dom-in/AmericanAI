//! The runtime's view of tools. Permission checks, sandboxing and approvals
//! live in the implementation (outside the model); the runtime adds execution
//! records so side effects are never repeated blindly.

use crate::state::Run;
use aai_gateway::ToolSpec;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

/// Starts the id a run waits for when its call is a question to the owner, not
/// an action held for approval. Such an id never names an approval request,
/// and is settled only by [`ApprovalResolution::Answered`].
pub const QUESTION_HOLD_PREFIX: &str = "question:";

/// What running a tool can change. Decides how an interrupted call is treated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolEffect {
    /// No side effects. Safe to run again.
    Read,
    /// Changes local state (files, branches).
    Write,
    /// Touches external systems (publish, send, spend).
    External,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolOutput {
    pub content: String,
    pub is_error: bool,
    /// Files this call created or changed, for the handover report.
    #[serde(default)]
    pub files_modified: Vec<String>,
    /// Set when nothing ran because the call is held for a person's decision:
    /// the id of that approval request. The engine then stops the run in
    /// `WaitingForApproval` instead of showing this output to the model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_for_approval: Option<String>,
    /// The call was started and then cancelled (emergency stop, or the run
    /// was stopped) before it finished. It may have partly taken effect. The
    /// engine records it as [`crate::ExecutionStatus::Cancelled`] and pauses
    /// the run instead of carrying on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cancelled: bool,
    /// The call held a secret: its arguments without it. The engine puts
    /// them in place of the originals in its records.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub masked_arguments: Option<serde_json::Value>,
}

impl ToolOutput {
    pub fn ok(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            is_error: false,
            files_modified: vec![],
            held_for_approval: None,
            cancelled: false,
            masked_arguments: None,
        }
    }
    pub fn error(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            is_error: true,
            files_modified: vec![],
            held_for_approval: None,
            cancelled: false,
            masked_arguments: None,
        }
    }
    /// Nothing ran: the call waits for the decision on approval `approval_id`.
    pub fn held(content: impl Into<String>, approval_id: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            is_error: true,
            files_modified: vec![],
            held_for_approval: Some(approval_id.into()),
            cancelled: false,
            masked_arguments: None,
        }
    }
    /// The call was cancelled while it ran; it may have partly taken effect.
    pub fn cancelled(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            is_error: true,
            files_modified: vec![],
            held_for_approval: None,
            cancelled: true,
            masked_arguments: None,
        }
    }
}

/// A person's decision on a held call, as the run is told it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "decision")]
pub enum ApprovalResolution {
    /// Approved, and the approved call has been run (exactly once, by the
    /// approval layer). This is its real output.
    Approved { output: ToolOutput },
    /// Rejected: the call never runs.
    Rejected { reason: Option<String> },
    /// The call was a question to the owner and this is the answer. Nothing
    /// was approved: the model only reads it.
    Answered { text: String },
}

impl ApprovalResolution {
    /// The tool result the model receives for the held call.
    pub(crate) fn into_output(self, tool: &str) -> ToolOutput {
        match self {
            Self::Approved { mut output } => {
                output.held_for_approval = None;
                output
            }
            Self::Answered { text } => ToolOutput::ok(text),
            Self::Rejected { reason } => {
                let why = reason
                    .as_deref()
                    .map(str::trim)
                    .filter(|r| !r.is_empty())
                    .map(|r| format!(" Reason given: {r}"))
                    .unwrap_or_default();
                ToolOutput::error(format!(
                    "REJECTED: a person reviewed this `{tool}` call and rejected it. It was not run and will not be.{why} \
                     Do not attempt the same thing another way. Continue with work that does not depend on it, or finish with what you have."
                ))
            }
        }
    }
}

#[async_trait]
pub trait ToolExecutor: Send + Sync {
    /// Tools this run may use.
    fn specs(&self, run: &Run) -> Vec<ToolSpec>;

    /// Side-effect class of a tool. Unknown tools must be treated as `External`.
    fn effect(&self, tool: &str) -> ToolEffect;

    /// Execute one call. Failures are returned as an error output for the
    /// model to see, not as a Rust error: a failed tool does not fail the run.
    async fn execute(&self, run: &Run, tool: &str, arguments: &serde_json::Value) -> ToolOutput;

    /// The decision on a held call, if it was made without
    /// `Engine::resolve_approval` being told (for example the application
    /// stopped between running the approved call and reporting it). `None`
    /// means still undecided, or unknown here: the run keeps waiting.
    /// Implementations must only look the decision up, never run anything.
    /// Tools expected to repeat the same call with the same result (polling
    /// a build, waiting for CI), which the loop breaker leaves alone.
    fn repeat_exempt(&self, _tool: &str) -> bool {
        false
    }

    async fn approval_resolution(
        &self,
        _run: &Run,
        _approval_id: &str,
    ) -> Option<ApprovalResolution> {
        None
    }
}

/// An executor with no tools, for conversation-only agents.
pub struct NoTools;

#[async_trait]
impl ToolExecutor for NoTools {
    fn specs(&self, _run: &Run) -> Vec<ToolSpec> {
        vec![]
    }
    fn effect(&self, _tool: &str) -> ToolEffect {
        ToolEffect::External
    }
    async fn execute(&self, _run: &Run, tool: &str, _arguments: &serde_json::Value) -> ToolOutput {
        ToolOutput::error(format!("unknown tool: {tool}"))
    }
}
