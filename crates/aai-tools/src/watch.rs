//! Watching the calls that run: the application learns what a tool really
//! ended with (exit code, output) without the employee having a say in it.
//!
//! A watch sees calls the gatekeeper has let through, both the ones that run
//! at once and the ones a person approved. It cannot change, delay for long
//! or refuse them; a problem in it is its own to log.

use crate::context::ToolContext;
use crate::error::ToolError;
use crate::output::ToolOutput;
use async_trait::async_trait;
use serde_json::Value;

#[async_trait]
pub trait CallWatch: Send + Sync {
    /// The call of `tool` is about to run. `None`: not of interest.
    async fn begin(&self, ctx: &ToolContext, tool: &str, args: &Value) -> Option<Box<dyn Watched>>;
}

/// One watched call. Dropped without [`Watched::end`] when the caller gave up
/// on the call before it ended.
#[async_trait]
pub trait Watched: Send {
    /// The tool's own outcome, before any of it is cut for the model.
    async fn end(self: Box<Self>, outcome: &Result<ToolOutput, ToolError>);
}
