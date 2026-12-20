//! Owner event hooks (FG-14): "when X happens, do Y", built from the
//! engine's own pieces.
//!
//! A hook is an ordinary workflow with an [`Trigger::Event`] trigger and one
//! action step, so everything the engine already enforces applies to it:
//! the emergency stop, the per-workflow rate caps, the event de-duplication
//! and own-event barriers, the risk gate of the approval policy, the
//! durable run history and the health record. This module only names the
//! owner-level events and the three hook actions, and turns a [`HookSpec`]
//! into a [`WorkflowSpec`].
//!
//! The actions are:
//! - **notify**: the application's `notify.owner` action;
//! - **start an automation**: [`START_AUTOMATION`], executed by the engine
//!   itself ([`crate::AutomationService::trigger_from_automation`]) with
//!   chain loop protection;
//! - **post a webhook**: [`POST_WEBHOOK`], executed by the application
//!   (it owns the HTTP client and the secrets).
//!
//! There is deliberately no shell or script action here. Anything that runs
//! a command goes through the application's tool permissions and approval
//! flow like any other tool call; a hook cannot bypass that.

use crate::action::{ActionCall, ActionSpec};
use crate::condition::Condition;
use crate::ids::WorkflowId;
use crate::model::{RetryPolicy, Step, Trigger, WorkflowSpec};
use aai_core::id::CompanyId;
use aai_core::{EventKind, RiskLevel};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Action kind that starts another automation.
pub const START_AUTOMATION: &str = "automation.start";
/// Action kind that sends an HTTP POST to the owner's URL.
pub const POST_WEBHOOK: &str = "webhook.post";
/// Longest chain of automations starting automations (A starts B starts C).
pub const MAX_HOOK_CHAIN: usize = 3;
/// Rate caps of a hook unless the owner sets lower or higher ones.
pub const DEFAULT_HOOK_RUNS_PER_HOUR: u32 = 6;
pub const DEFAULT_HOOK_RUNS_PER_DAY: u32 = 48;
/// The owner may not raise a hook above this many runs per hour.
pub const MAX_HOOK_RUNS_PER_HOUR: u32 = 60;
pub const MAX_HOOK_NAME: usize = 120;
pub const MAX_WEBHOOK_URL: usize = 2048;

/// The lifecycle events a hook can react to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OwnerEvent {
    /// A task reached `completed`.
    TaskDone,
    /// A pull request was opened (signal topic `pr.opened`).
    PrOpened,
    /// A CI run failed (`CiStatusChanged` with a failed state, or signal `ci.failed`).
    CiFailed,
    /// A budget reached its warning level (80% unless the owner changed it).
    BudgetWarning,
    /// An agent run is blocked, asked for help or failed.
    RunNeedsAttention,
}

impl OwnerEvent {
    pub const ALL: [OwnerEvent; 5] = [
        Self::TaskDone,
        Self::PrOpened,
        Self::CiFailed,
        Self::BudgetWarning,
        Self::RunNeedsAttention,
    ];

    /// Signal topic the application may use for this event when it has no
    /// bus event for it (delivered through `AutomationService::on_signal`).
    pub fn topic(self) -> &'static str {
        match self {
            Self::TaskDone => "task.done",
            Self::PrOpened => "pr.opened",
            Self::CiFailed => "ci.failed",
            Self::BudgetWarning => "budget.warning",
            Self::RunNeedsAttention => "run.needs_attention",
        }
    }

    fn kinds(self) -> Vec<EventKind> {
        match self {
            Self::TaskDone => vec![EventKind::TaskStatusChanged],
            Self::PrOpened => vec![],
            Self::CiFailed => vec![EventKind::CiStatusChanged],
            Self::BudgetWarning => vec![EventKind::BudgetWarning],
            Self::RunNeedsAttention => vec![
                EventKind::AgentBlocked,
                EventKind::AgentRequestedHelp,
                EventKind::AgentFailed,
            ],
        }
    }

    fn filter(self) -> Condition {
        match self {
            Self::TaskDone => Condition::new(format!(
                "event.topic == \"{}\" or payload.to == \"completed\"",
                self.topic()
            )),
            Self::CiFailed => Condition::new(format!(
                "event.topic == \"{}\" or payload.status == \"failed\" or payload.state == \"failed\" or payload.conclusion == \"failure\"",
                self.topic()
            )),
            _ => Condition::always(),
        }
    }

    /// The event trigger of a hook on this event.
    pub fn trigger(self) -> Trigger {
        Trigger::Event {
            kinds: self.kinds(),
            topics: vec![self.topic().to_string()],
            filter: self.filter(),
        }
    }

    /// Which owner event a trigger is, if it is exactly one of them.
    pub fn of(trigger: &Trigger) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.trigger() == *trigger)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::TaskDone => "a task is done",
            Self::PrOpened => "a pull request is opened",
            Self::CiFailed => "CI fails",
            Self::BudgetWarning => "a budget reaches its warning level",
            Self::RunNeedsAttention => "a run needs attention",
        }
    }
}

/// What a hook does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HookAction {
    /// Notify the owner. `title` may use `{{ trigger.event.summary }}`.
    Notify {
        title: String,
        #[serde(default)]
        body: Option<String>,
    },
    /// Start another automation, with this event as its payload.
    StartAutomation { workflow_id: WorkflowId },
    /// POST the event (ids and summary, never secrets) as JSON to `url`.
    /// `secret_ref` names an `automation.*` secret used to sign the body.
    PostWebhook {
        url: String,
        #[serde(default)]
        secret_ref: Option<String>,
    },
}

/// The owner's hook, as the "On event" form sends it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HookSpec {
    pub name: String,
    #[serde(default)]
    pub company: Option<CompanyId>,
    pub event: OwnerEvent,
    pub action: HookAction,
    /// Defaults to [`DEFAULT_HOOK_RUNS_PER_HOUR`].
    #[serde(default)]
    pub max_runs_per_hour: Option<u32>,
}

/// `http(s)` on this computer, or `https` anywhere; no credentials in the URL.
pub fn check_webhook_url(url: &str) -> Result<(), String> {
    let url = url.trim();
    if url.is_empty() || url.len() > MAX_WEBHOOK_URL {
        return Err(format!(
            "a webhook URL is required (at most {MAX_WEBHOOK_URL} characters)"
        ));
    }
    if url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("the webhook URL contains spaces or control characters".into());
    }
    let (scheme, rest) = url
        .split_once("://")
        .ok_or_else(|| "the webhook URL must start with https://".to_string())?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() {
        return Err("the webhook URL has no host".into());
    }
    if authority.contains('@') {
        return Err("put credentials in a signing secret, not in the webhook URL".into());
    }
    let host = match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or_default(),
        None => authority.split(':').next().unwrap_or_default(),
    }
    .to_ascii_lowercase();
    let loopback = host == "localhost" || host == "::1" || host.starts_with("127.");
    match scheme.to_ascii_lowercase().as_str() {
        "https" => Ok(()),
        "http" if loopback => Ok(()),
        "http" => Err("webhooks to other machines must use https://".into()),
        other => Err(format!("unsupported webhook scheme \"{other}\"")),
    }
}

impl HookAction {
    pub fn call(&self) -> ActionCall {
        let params = match self {
            Self::Notify { title, body } => json!({
                "title": title,
                "body": body.clone().unwrap_or_else(|| "{{ trigger.event.summary }}".into()),
                "severity": "info",
            }),
            Self::StartAutomation { workflow_id } => json!({ "workflow_id": workflow_id }),
            Self::PostWebhook { url, secret_ref } => {
                json!({ "url": url.trim(), "secret_ref": secret_ref })
            }
        };
        let kind = match self {
            Self::Notify { .. } => "notify.owner",
            Self::StartAutomation { .. } => START_AUTOMATION,
            Self::PostWebhook { .. } => POST_WEBHOOK,
        };
        ActionCall {
            kind: kind.into(),
            params,
        }
    }

    fn check(&self) -> Result<(), String> {
        match self {
            Self::Notify { title, .. } if title.trim().is_empty() => {
                Err("a notification needs a title".into())
            }
            Self::PostWebhook { url, secret_ref } => {
                check_webhook_url(url)?;
                match secret_ref {
                    Some(r) if !r.starts_with("automation.") => {
                        Err("a webhook signing secret must be named \"automation....\"".into())
                    }
                    _ => Ok(()),
                }
            }
            _ => Ok(()),
        }
    }
}

impl HookSpec {
    /// The workflow for this hook. It starts switched off.
    pub fn to_workflow(&self) -> Result<WorkflowSpec, String> {
        let name = self.name.trim();
        if name.is_empty() || name.chars().count() > MAX_HOOK_NAME {
            return Err(format!(
                "a hook needs a name of at most {MAX_HOOK_NAME} characters"
            ));
        }
        self.action.check()?;
        let per_hour = self.max_runs_per_hour.unwrap_or(DEFAULT_HOOK_RUNS_PER_HOUR);
        if per_hour == 0 || per_hour > MAX_HOOK_RUNS_PER_HOUR {
            return Err(format!(
                "a hook may run between 1 and {MAX_HOOK_RUNS_PER_HOUR} times per hour"
            ));
        }
        let call = self.action.call();
        let mut step = Step::action("act", call.kind, call.params).named(name);
        if matches!(self.action, HookAction::PostWebhook { .. }) {
            step = step.with_retry(RetryPolicy {
                max_attempts: 2,
                ..RetryPolicy::default()
            });
        }
        let mut spec = WorkflowSpec::new(name, self.event.trigger(), vec![step]);
        spec.company = self.company;
        spec.description = format!("When {}.", self.event.label());
        spec.enabled = false;
        spec.max_runs_per_hour = Some(per_hour);
        spec.max_runs_per_day = Some(DEFAULT_HOOK_RUNS_PER_DAY.max(per_hour));
        Ok(spec)
    }
}

/// The two actions the engine and the application add for hooks. `notify`
/// is the application's existing `notify.owner`.
pub fn hook_action_specs() -> Vec<ActionSpec> {
    let text = || json!({"type": "string"});
    vec![
        ActionSpec::new(
            START_AUTOMATION,
            "Start another automation with this event as its payload. Returns {workflow_run_id} or {skipped}.",
        )
        .title("Start an automation")
        .uses_model(false)
        .schema(json!({
            "type": "object",
            "required": ["workflow_id"],
            "properties": {"workflow_id": text()}
        }))
        .idempotent(true),
        ActionSpec::new(
            POST_WEBHOOK,
            "POST the event (ids and summary) as JSON to the owner's URL. Returns {status}.",
        )
        .title("Post a webhook")
        .uses_model(false)
        .risk(RiskLevel::Medium)
        .schema(json!({
            "type": "object",
            "required": ["url"],
            "properties": {"url": text(), "secret_ref": {"type": ["string", "null"]}}
        })),
    ]
}

/// The automations that led to a run started by [`START_AUTOMATION`]
/// (`trigger.payload.hook_chain`), oldest first.
pub fn hook_chain(trigger_payload: &Value) -> Vec<WorkflowId> {
    trigger_payload
        .get("hook_chain")
        .and_then(Value::as_array)
        .map(|ids| {
            ids.iter()
                .filter_map(|v| v.as_str().and_then(|s| s.parse().ok()))
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
#[path = "hooks_tests.rs"]
mod tests;
