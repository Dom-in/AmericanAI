//! Destructive calls in the gatekeeper (see [`crate::destructive`]).
//!
//! A destructive call is held for a person's one-time approval whatever the
//! approval policy says (only a policy denial or the emergency stop refuses
//! it outright), and standing and run grants are never consulted for it:
//! approving "always" for a tool must not also approve wiping a folder with
//! it. The hard-refused list still applies first. Once approved, the files
//! it touches are snapshotted before it runs; if that fails, it does not run.
//! The decision is in [`super::judge`]; this is the snapshot.

use super::{ToolRegistry, Vetted};
use crate::context::ToolContext;
use crate::error::ToolError;

impl ToolRegistry {
    /// Snapshot what an approved destructive call will touch. An error means
    /// the call must not run.
    pub(super) async fn snapshot_destructive(
        &self,
        ctx: &ToolContext,
        vetted: &Vetted,
    ) -> Result<(), ToolError> {
        let Some(d) = &vetted.destructive else {
            return Ok(());
        };
        if d.snapshot.is_empty() {
            return Ok(());
        }
        let tool = &vetted.tool.descriptor().id;
        let Some(snapshots) = &self.snapshots else {
            tracing::warn!(%tool, files = d.snapshot.len(),
                "no undo snapshot store is configured; the destructive call runs without one");
            return Ok(());
        };
        match snapshots.capture(ctx, &d.snapshot).await {
            Ok(n) => {
                tracing::info!(%tool, files = n, "undo snapshot taken before a destructive call");
                Ok(())
            }
            Err(e) => Err(ToolError::PolicyDenied(format!(
                "the undo snapshot before this destructive action failed ({e}); the action was not run and remains approved"
            ))),
        }
    }
}
