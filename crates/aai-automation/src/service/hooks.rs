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
use crate::ids::{WorkflowId, WorkflowRunId};
use crate::model::{TriggerInfo, TriggerKind};
use crate::store::Guard;
use serde_json::json;

/// Signal-style topic recorded on runs started by another automation.
pub const STARTED_BY_AUTOMATION: &str = "automation.started";

/// The finished or running automation a chained run comes from.
pub(super) struct StartedBy<'a> {
    pub workflow: WorkflowId,
    pub run: WorkflowRunId,
    /// What started that run; carries the chain so far.
    pub trigger: &'a TriggerInfo,
    /// De-duplication key: one start per key and target.
    pub key: String,
    pub topic: &'static str,
    pub summary: String,
}

impl AutomationService {
    /// Start `target` on behalf of the run in `from`. The new run's payload
    /// carries the chain so far, the starting run's id, and the event that
    /// started the chain.
    pub async fn trigger_from_automation(
        &self,
        target: WorkflowId,
        from: &RunContext,
    ) -> AutomationResult<TriggerOutcome> {
        self.start_chained(
            target,
            StartedBy {
                workflow: from.workflow_id,
                run: from.run_id,
                trigger: &from.trigger,
                key: format!("hook:{}:{}", from.run_id, from.step_id),
                topic: STARTED_BY_AUTOMATION,
                summary: format!("Started by automation \"{}\"", from.workflow_name),
            },
        )
        .await
    }

    /// Start `target` because of another automation's run, with every
    /// barrier described above.
    pub(super) async fn start_chained(
        &self,
        target: WorkflowId,
        by: StartedBy<'_>,
    ) -> AutomationResult<TriggerOutcome> {
        let mut chain = hook_chain(&by.trigger.payload);
        chain.push(by.workflow);
        if chain.contains(&target) || chain.len() >= MAX_HOOK_CHAIN {
            tracing::warn!(workflow = %target, from = %by.workflow, depth = chain.len(), "automation: hook loop refused");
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
        let origin = by
            .trigger
            .payload
            .get("origin_event")
            .cloned()
            .or_else(|| by.trigger.event.clone())
            .unwrap_or(serde_json::Value::Null);
        let trigger = TriggerInfo {
            kind: TriggerKind::Event,
            payload: json!({
                "hook_chain": chain,
                "started_by_run": by.run,
                "started_by_workflow": by.workflow,
                "origin_event": origin,
            }),
            event: Some(json!({
                "id": by.key,
                "kind": null,
                "topic": by.topic,
                "at": self.now(),
                "summary": by.summary,
            })),
            actor: Some(format!("automation:{}", by.workflow)),
        };
        self.admit(&wf, trigger, Guard::Event { event_id: by.key })
            .await
    }
}
