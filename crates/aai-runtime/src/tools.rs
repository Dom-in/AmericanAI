//! The runtime's view of tools. Permission checks, sandboxing and approvals
//! live in the implementation (outside the model); the runtime adds execution
//! records so side effects are never repeated blindly.

use crate::state::Run;
use aai_gateway::ToolSpec;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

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
}

impl ToolOutput {
    pub fn ok(content: impl Into<String>) -> Self {
        Self { content: content.into(), is_error: false, files_modified: vec![] }
    }
    pub fn error(content: impl Into<String>) -> Self {
        Self { content: content.into(), is_error: true, files_modified: vec![] }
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
