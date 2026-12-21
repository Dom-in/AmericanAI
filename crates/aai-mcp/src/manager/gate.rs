//! A place for the application's own rule about single tool calls.

use super::McpManager;
use crate::config::{CallScope, McpServer};
use crate::error::{McpError, McpResult};
use async_trait::async_trait;
use serde_json::Value;

/// Asked before every tool call, with the arguments as they would be sent:
/// once before connecting and again just before the call goes out. An error
/// refuses the call. It can only add a refusal; every other check still holds.
#[async_trait]
pub trait CallGate: Send + Sync {
    /// `tool` is the server's own name for the tool.
    async fn check(
        &self,
        server: &McpServer,
        scope: &CallScope,
        tool: &str,
        arguments: &Value,
    ) -> McpResult<()>;
}

impl McpManager {
    /// Set the gate, once. A second gate is refused rather than ignored.
    pub fn with_call_gate(self, gate: std::sync::Arc<dyn CallGate>) -> McpResult<Self> {
        self.inner
            .gate
            .set(gate)
            .map_err(|_| McpError::Conflict("a call gate is already set".into()))?;
        Ok(self)
    }

    pub(super) async fn pass_gate(
        &self,
        server: &McpServer,
        scope: &CallScope,
        tool: &str,
        arguments: &Value,
    ) -> McpResult<()> {
        match self.inner.gate.get() {
            Some(gate) => gate.check(server, scope, tool, arguments).await,
            None => Ok(()),
        }
    }
}
