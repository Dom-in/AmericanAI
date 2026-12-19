//! `app.close`.

use super::util::{blocking, describe_exit, descriptor, lock, wt_error};
use super::{APP_CONTROL, WintestToolset};
use aai_core::RiskLevel;
use aai_tools::{Effect, Tool, ToolContext, ToolDescriptor, ToolError, ToolOutput};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::time::Duration;

// ---- app.close --------------------------------------------------------------------------

pub(super) struct AppClose {
    descriptor: ToolDescriptor,
    set: WintestToolset,
}

impl AppClose {
    pub(super) fn new(set: WintestToolset) -> Self {
        let descriptor = descriptor(
            "app.close",
            "Close application under test",
            "Close an application you launched: its windows are asked to close, and whatever is left of its process \
             tree is killed after a short grace period. Reports how it exited (a crash is reported as such).",
            json!({
                "type": "object",
                "required": ["app_id"],
                "additionalProperties": false,
                "properties": {"app_id": {"type": "string", "maxLength": 64}}
            }),
            "How the application exited.",
            APP_CONTROL,
            Duration::from_secs(30),
            RiskLevel::Low,
            Effect::External,
        );
        Self { descriptor, set }
    }
}

#[async_trait]
impl Tool for AppClose {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let session = self.set.session(ctx, &args)?;
        if let Some(state) = lock(&self.set.inner.runs).get_mut(&ctx.run_id) {
            state.apps.remove(&session.id);
        }
        let grace = self.set.inner.limits.close_grace;
        let id = session.id.clone();
        let exit =
            blocking(move || session.process.close_gracefully(grace).map_err(wt_error)).await?;
        Ok(
            ToolOutput::text(format!("Closed {id}: {}.", describe_exit(&exit))).with_data(json!({
                "app_id": id,
                "exit_code": exit.code,
                "crashed": exit.crashed(),
            })),
        )
    }
}
