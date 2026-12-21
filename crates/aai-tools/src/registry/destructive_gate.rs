//! Destructive calls in the gatekeeper (see [`crate::destructive`]).
//!
//! A destructive call is held for a person's one-time approval whatever the
//! approval policy says (only a policy denial or the emergency stop refuses
//! it outright), and standing and run grants are never consulted for it:
//! approving "always" for a tool must not also approve wiping a folder with
//! it. The hard-refused list still applies first. Once approved, the files
//! it touches are snapshotted before it runs; if that fails, it does not run.

use super::attempt::Attempt;
use super::exec::Held;
use super::{ToolRegistry, Vetted, grant_gate, net_gate};
use crate::audit::AuditDecision;
use crate::context::ToolContext;
use crate::error::ToolError;
use crate::output::ToolResult;
use aai_core::RiskLevel;
use serde_json::Value;

impl ToolRegistry {
    /// Hold a destructive call for a person, after the hard-refused check.
    pub(super) async fn hold_destructive(
        &self,
        attempt: Attempt<'_>,
        vetted: Vetted,
        risk: RiskLevel,
        args: Value,
    ) -> ToolResult {
        let ctx = attempt.ctx;
        if let Some(error) = grant_gate::hard_refused(ctx, &vetted, risk, &args) {
            return self
                .refuse(attempt, AuditDecision::DeniedPolicy, error)
                .await;
        }
        let descriptor = vetted.tool.descriptor().clone();
        // A call outside the network allowlist says so on the same card.
        let network = net_gate::undeclared(ctx, &vetted, &args).map(|e| e.to_string());
        let note = vetted.destructive.as_ref().map(|d| match &network {
            Some(n) => format!("{}\n{n}", d.card_text()),
            None => d.card_text(),
        });
        let held = Held {
            descriptor: &descriptor,
            assessment: &vetted.assessment,
            risk,
            note,
            destructive: true,
            outgoing: None,
        };
        self.hold_for_approval(attempt, held, args).await
    }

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
