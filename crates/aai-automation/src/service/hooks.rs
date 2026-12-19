//! Starting an automation from another automation's step (the hook action
//! [`crate::hooks::START_AUTOMATION`]), with loop protection.
//!
//! Barriers, on top of the usual ones in `trigger.rs`:
//! 1. an automation never starts itself;
//! 2. the chain of automations that led to a run travels in its payload
//!    (`hook_chain`), and an automation already in the chain is not started
//!    again (A starts B starts A is refused);
//! 3. chains longer than [`MAX_HOOK_CHAIN`] are refused;
//! 4. one step of one run starts the target at most once (de-duplicated
//!    like an event), so a retried or resumed step does not start it twice;
//! 5. the target's own rate caps and daily model-run caps still apply: the
//!    run counts as unprompted, never as one a person started.

use super::AutomationService;
use super::trigger::{SkipReason, TriggerOutcome};
use crate::action::RunContext;
use crate::error::AutomationResult;
use crate::hooks::{MAX_HOOK_CHAIN, hook_chain};
use crate::ids::WorkflowId;
use crate::model::{TriggerInfo, TriggerKind};
use crate::store::Guard;
use serde_json::json;

/// Signal-style topic recorded on runs started by another automation.
pub const STARTED_BY_AUTOMATION: &str = "automation.started";

impl AutomationService {
    /// Start `target` on behalf of the run in `from`. The new run's payload
    /// carries the chain so far, the starting run's id, and the event that
    /// started the chain.
    pub async fn trigger_from_automation(
        &self,
        target: WorkflowId,
        from: &RunContext,
    ) -> AutomationResult<TriggerOutcome> {
        let mut chain = hook_chain(&from.trigger.payload);
        chain.push(from.workflow_id);
        if target == from.workflow_id || chain.contains(&target) || chain.len() >= MAX_HOOK_CHAIN {
            tracing::warn!(workflow = %target, from = %from.workflow_id, depth = chain.len(), "automation: hook loop refused");
            return Ok(TriggerOutcome::Skipped(SkipReason::HookLoop {
                chain: chain.iter().map(ToString::to_string).collect(),
            }));
        }
        let wf = self.get(target).await?;
        if !self.stopped()
            && let Some(reason) = self.check_hold(&wf, TriggerKind::Event).await?
        {
            return Ok(TriggerOutcome::Skipped(SkipReason::Held { detail: reason }));
        }
        let key = format!("hook:{}:{}", from.run_id, from.step_id);
        let origin = from
            .trigger
            .payload
            .get("origin_event")
            .cloned()
            .or_else(|| from.trigger.event.clone())
            .unwrap_or(serde_json::Value::Null);
        let trigger = TriggerInfo {
            kind: TriggerKind::Event,
            payload: json!({
                "hook_chain": chain,
                "started_by_run": from.run_id,
                "started_by_workflow": from.workflow_id,
                "origin_event": origin,
            }),
            event: Some(json!({
                "id": key,
                "kind": null,
                "topic": STARTED_BY_AUTOMATION,
                "at": self.now(),
                "summary": format!("Started by automation \"{}\"", from.workflow_name),
            })),
            actor: Some(format!("automation:{}", from.workflow_id)),
        };
        self.admit(&wf, trigger, Guard::Event { event_id: key })
            .await
    }
}
