//! Steps of the workflow graph and what each kind does.

use super::*;

/// Canvas coordinates for the visual editor. Ignored by the engine.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Position {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    /// Unique within the workflow; letters, digits, `_` and `-`.
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(flatten)]
    pub kind: StepKind,
    /// The step to run after this one. `None` ends the run successfully.
    /// Not used by `branch` and `stop`.
    #[serde(default)]
    pub next: Option<String>,
    #[serde(default)]
    pub position: Option<Position>,
}

impl Step {
    pub fn new(id: impl Into<String>, kind: StepKind) -> Self {
        let id = id.into();
        Self {
            name: id.clone(),
            id,
            kind,
            next: None,
            position: None,
        }
    }

    /// An action step.
    pub fn action(id: impl Into<String>, kind: impl Into<String>, params: Value) -> Self {
        Self::new(
            id,
            StepKind::Action {
                action: ActionCall {
                    kind: kind.into(),
                    params,
                },
                retry: None,
                timeout_secs: None,
            },
        )
    }

    pub fn then(mut self, next: impl Into<String>) -> Self {
        self.next = Some(next.into());
        self
    }

    pub fn named(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    /// The name shown to people: the step's own, or its id.
    pub fn label(&self) -> &str {
        if self.name.trim().is_empty() {
            &self.id
        } else {
            &self.name
        }
    }

    /// Override the workflow's retry policy. Only action steps retry; on any
    /// other kind this does nothing.
    pub fn with_retry(mut self, policy: RetryPolicy) -> Self {
        if let StepKind::Action { retry, .. } = &mut self.kind {
            *retry = Some(policy);
        }
        self
    }

    /// Override the engine's per-attempt time limit. Only action steps have
    /// one; on any other kind this does nothing.
    pub fn with_timeout(mut self, secs: u64) -> Self {
        if let StepKind::Action { timeout_secs, .. } = &mut self.kind {
            *timeout_secs = Some(secs);
        }
        self
    }

    /// Every possible exit of this step: label and target (a `None` target ends the run).
    pub fn exits(&self) -> Vec<(EdgeLabel, Option<&str>)> {
        let next = (EdgeLabel::Next, self.next.as_deref());
        match &self.kind {
            StepKind::Branch {
                then, otherwise, ..
            } => vec![
                (EdgeLabel::Then, then.as_deref()),
                (EdgeLabel::Otherwise, otherwise.as_deref()),
            ],
            StepKind::Stop { .. } => vec![],
            StepKind::WaitForEvent { on_timeout, .. } => {
                vec![next, (EdgeLabel::OnTimeout, on_timeout.as_deref())]
            }
            StepKind::Approval { on_reject, .. } => {
                vec![next, (EdgeLabel::OnReject, on_reject.as_deref())]
            }
            StepKind::Action { .. } | StepKind::Delay { .. } | StepKind::WaitUntil { .. } => {
                vec![next]
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StepKind {
    /// Domain work, performed by the application's `ActionExecutor`.
    Action {
        action: ActionCall,
        /// Overrides the workflow retry policy for this step.
        #[serde(default)]
        retry: Option<RetryPolicy>,
        /// Overrides the engine's default per-attempt time limit.
        #[serde(default)]
        timeout_secs: Option<u64>,
    },
    /// Evaluate a condition and continue with `then` or `otherwise`.
    /// A missing target ends the run successfully.
    Branch {
        condition: Condition,
        #[serde(default)]
        then: Option<String>,
        #[serde(default)]
        otherwise: Option<String>,
    },
    /// Pause for a fixed time. Durable: survives restarts.
    Delay { seconds: u64 },
    /// Pause until a moment in time: an RFC 3339 timestamp, or a template
    /// that renders to one (`{{ trigger.payload.due_at }}`). A moment already
    /// in the past continues immediately.
    WaitUntil { at: String },
    /// Pause until a matching event arrives, or the timeout passes. The filter
    /// sees the run context plus `event` (the candidate event). The matched
    /// event becomes the step's output. On timeout the run continues at
    /// `on_timeout`, or fails when there is none.
    WaitForEvent {
        #[serde(default)]
        kinds: Vec<EventKind>,
        #[serde(default)]
        topics: Vec<String>,
        #[serde(default)]
        filter: Condition,
        timeout_secs: u64,
        #[serde(default)]
        on_timeout: Option<String>,
    },
    /// Pause until a human approves or rejects. On rejection (or a timeout
    /// that denies) the run continues at `on_reject`, or is cancelled / failed
    /// when there is none.
    Approval {
        /// What the approver is asked; `{{ }}` placeholders are rendered.
        prompt: String,
        #[serde(default)]
        timeout_secs: Option<u64>,
        /// What `timeout_secs` without an answer means.
        #[serde(default)]
        if_unanswered: IfUnanswered,
        #[serde(default)]
        on_reject: Option<String>,
    },
    /// End the run here.
    Stop {
        #[serde(default)]
        outcome: StopOutcome,
        #[serde(default)]
        message: String,
    },
}

impl StepKind {
    /// Stable name of the kind, as it appears in JSON.
    pub fn name(&self) -> &'static str {
        match self {
            StepKind::Action { .. } => "action",
            StepKind::Branch { .. } => "branch",
            StepKind::Delay { .. } => "delay",
            StepKind::WaitUntil { .. } => "wait_until",
            StepKind::WaitForEvent { .. } => "wait_for_event",
            StepKind::Approval { .. } => "approval",
            StepKind::Stop { .. } => "stop",
        }
    }
}

/// What an approval step does when its timeout passes without an answer.
/// Approving is deliberately not one of the choices: only a person approves.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IfUnanswered {
    /// Treat it as a no.
    #[default]
    Deny,
    /// Keep waiting, and ask again every `timeout_secs`.
    Remind,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopOutcome {
    #[default]
    Success,
    /// Successful with nothing to report: no notification.
    Silent,
    Failure,
}
