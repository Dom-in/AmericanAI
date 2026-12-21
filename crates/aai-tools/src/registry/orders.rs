//! A quiet notice when something an employee read tries to give it orders.
//!
//! The model already sees the text fenced as data, with a warning
//! ([`crate::fence_untrusted`]). Work goes on: a manual about this very
//! subject reads the same, and what an employee may do is decided by the
//! gatekeeper, never by a file.

use super::ToolRegistry;
use crate::context::ToolContext;
use crate::output::ToolResult;
use aai_core::{Event, EventKind};
use aai_security::injection::orders;
use serde_json::json;

impl ToolRegistry {
    pub(super) fn notice_orders(&self, ctx: &ToolContext, action: &str, result: &ToolResult) {
        let Some(bus) = &self.events else { return };
        if !result.untrusted {
            return;
        }
        let found = orders(&result.content);
        let Some(first) = found.first() else { return };
        // Neither the text nor an excerpt: it would only be passed on.
        bus.publish(Event::new(
            EventKind::OrdersInContent,
            action.to_string(),
            json!({
                "tool": result.tool,
                "action": action,
                "rule": first.rule,
                "run_id": ctx.run_id,
                "employee_id": ctx.employee_id,
                "task_id": ctx.task_id,
                "company_id": ctx.company_id,
            }),
        ));
    }
}
