//! Package network allowlists in the gatekeeper (see [`crate::netscope`]).
//!
//! Checked after vetting and after the approval policy, before grants: a
//! call to a host no package of the run was granted is never covered by a
//! standing or run grant. It is held for a person when someone can answer,
//! refused otherwise. An approved call runs with exactly the hosts the
//! person saw added to the scope, so its redirect hops are still checked.

use super::attempt::panic_message;
use super::{ToolRegistry, Vetted};
use crate::context::ToolContext;
use crate::error::ToolError;
use crate::grants::Attendance;
use crate::netscope::{NetTargets, hosts_of};
use crate::tool::Tool;
use aai_core::{Event, EventKind};
use serde_json::{Value, json};
use std::sync::Arc;

/// The tool's own report of where a call connects; a panic counts as unknown.
fn targets(tool: &Arc<dyn Tool>, ctx: &ToolContext, args: &Value) -> NetTargets {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        tool.network_targets(ctx, args)
    }))
    .unwrap_or_else(|p| {
        tracing::error!(tool = %tool.descriptor().id, panic = %panic_message(p.as_ref()), "network_targets panicked; treating the call's destinations as unknown");
        NetTargets::Unknown
    })
}

/// `Some(error)` when the run has a network scope and the call reaches a
/// host outside it (or cannot say where it goes).
pub(super) fn undeclared(ctx: &ToolContext, vetted: &Vetted, args: &Value) -> Option<ToolError> {
    let scope = ctx.network_scope.as_ref()?;
    match targets(&vetted.tool, ctx, args) {
        NetTargets::None | NetTargets::InstalledService => None,
        NetTargets::Unknown => Some(ToolError::NetworkNotDeclared {
            host: "(not known in advance)".into(),
            reason: format!(
                "{} cannot say which hosts it will contact, and this run carries third-party package content ({}) with a network limit",
                vetted.tool.descriptor().id,
                scope.packages().join(", ")
            ),
        }),
        NetTargets::Urls(urls) if urls.is_empty() => Some(ToolError::NetworkNotDeclared {
            host: "(none)".into(),
            reason: "the call reported no destination".into(),
        }),
        NetTargets::Urls(urls) => urls.iter().find_map(|u| scope.check_url(u).err()),
    }
}

/// Whether someone can answer an approval request for this run now.
pub(super) fn person_can_answer(ctx: &ToolContext) -> bool {
    match ctx.attendance {
        Attendance::Attended => true,
        Attendance::Unattended { approver_reachable } => approver_reachable,
    }
}

/// For a person-approved call: the context with the approved destinations
/// added to the run's scope. `None` when there is no scope to widen.
pub(super) fn approved_context(
    registry: &ToolRegistry,
    ctx: &ToolContext,
    tool: &str,
    args: &Value,
) -> Option<ToolContext> {
    let scope = ctx.network_scope.as_ref()?;
    let tool = registry.get(tool)?;
    let hosts = hosts_of(&targets(tool, ctx, args));
    if hosts.is_empty() {
        return None;
    }
    let mut widened = ctx.clone();
    widened.network_scope = Some(Arc::new((**scope).clone().with_approved(hosts)));
    Some(widened)
}

impl ToolRegistry {
    /// Show a refused undeclared-host call (the audit row is written by `refuse`).
    pub(super) fn publish_network_refusal(&self, ctx: &ToolContext, tool: &str, error: &ToolError) {
        tracing::warn!(tool, run = %ctx.run_id, error = %error, "network call to an undeclared host refused");
        let Some(bus) = &self.events else { return };
        let packages: Vec<String> = ctx
            .network_scope
            .as_ref()
            .map(|s| s.packages().into_iter().map(str::to_string).collect())
            .unwrap_or_default();
        let host = match error {
            ToolError::NetworkNotDeclared { host, .. } => host.clone(),
            _ => String::new(),
        };
        bus.publish(Event::new(
            EventKind::AgentBlocked,
            format!("Network call refused: {host} is not declared by the run's packages"),
            json!({
                "reason": "network_not_declared",
                "tool": tool,
                "host": host,
                "packages": packages,
                "run_id": ctx.run_id,
                "employee_id": ctx.employee_id,
                "task_id": ctx.task_id,
                "company_id": ctx.company_id,
            }),
        ));
    }
}
