//! Run and step records.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    /// Accepted, not started yet (or held: emergency stop, `queue` concurrency).
    Queued,
    Running,
    WaitingApproval,
    WaitingEvent,
    /// Waiting for a delay, a wait-until or a retry backoff.
    Sleeping,
    /// The app stopped while a non-idempotent action was executing. Nobody
    /// knows whether its side effect happened; a human must decide
    /// (`AutomationService::resolve_verification`).
    NeedsVerification,
    Succeeded,
    /// Succeeded with nothing to report. Must not raise a notification.
    SucceededSilently,
    Failed,
    Cancelled,
}

impl RunStatus {
    pub const ALL: [RunStatus; 10] = [
        RunStatus::Queued,
        RunStatus::Running,
        RunStatus::WaitingApproval,
        RunStatus::WaitingEvent,
        RunStatus::Sleeping,
        RunStatus::NeedsVerification,
        RunStatus::Succeeded,
        RunStatus::SucceededSilently,
        RunStatus::Failed,
        RunStatus::Cancelled,
    ];

    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            RunStatus::Succeeded
                | RunStatus::SucceededSilently
                | RunStatus::Failed
                | RunStatus::Cancelled
        )
    }

    pub fn as_str(self) -> &'static str {
        match self {
            RunStatus::Queued => "queued",
            RunStatus::Running => "running",
            RunStatus::WaitingApproval => "waiting_approval",
            RunStatus::WaitingEvent => "waiting_event",
            RunStatus::Sleeping => "sleeping",
            RunStatus::NeedsVerification => "needs_verification",
            RunStatus::Succeeded => "succeeded",
            RunStatus::SucceededSilently => "succeeded_silently",
            RunStatus::Failed => "failed",
            RunStatus::Cancelled => "cancelled",
        }
    }
}

/// What started a run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TriggerInfo {
    pub kind: TriggerKind,
    /// Trigger data, available to conditions and templates as
    /// `trigger.payload` (alias `payload`).
    ///
    /// * schedule: `{scheduled_for, catch_up}`
    /// * event: the event payload (the whole event is under `trigger.event`)
    /// * webhook: `{body, headers}`
    /// * manual: whatever the caller passed
    pub payload: Value,
    /// For event triggers: `{id, kind, topic, at, summary}` of the event.
    #[serde(default)]
    pub event: Option<Value>,
    /// Who or what asked, for manual runs.
    #[serde(default)]
    pub actor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkflowRun {
    pub id: WorkflowRunId,
    pub workflow_id: WorkflowId,
    /// The definition version this run executes, fixed when it was triggered.
    pub workflow_version: u32,
    pub company: Option<CompanyId>,
    pub trigger: TriggerInfo,
    pub status: RunStatus,
    /// The step being executed or waited on; `None` once finished.
    pub current_step: Option<String>,
    /// When a sleeping or waiting run is next due (retry, delay, timeout).
    pub wake_at: Option<DateTime<Utc>>,
    /// Why the run failed, was cancelled or needs verification.
    pub error: Option<String>,
    /// The step the failure happened in.
    pub failed_step: Option<String>,
    /// Number of steps started so far.
    pub steps_started: u32,
    /// Action attempts made so far, across all steps.
    pub attempts: u32,
    pub created_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    Running,
    /// Failed, waiting for the backoff before the next attempt.
    Retrying,
    Sleeping,
    WaitingEvent,
    WaitingApproval,
    /// Was executing when the app stopped.
    Interrupted,
    Succeeded,
    Failed,
    TimedOut,
    Rejected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalSource {
    /// An `approval` step in the workflow.
    Gate,
    /// The engine's approval policy held an action because of its risk level.
    Risk,
    /// The action itself answered `NeedsApproval`.
    Action,
    /// The owner's per-run cost limit ([`crate::cost_check`]): the estimate is
    /// above it, or there is none. Only the owner may decide it.
    Cost,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApprovalDecisionRecord {
    pub approved: bool,
    /// Who decided (a user name or id supplied by the application).
    pub by: String,
    #[serde(default)]
    pub note: Option<String>,
    pub at: DateTime<Utc>,
}

/// The approval attached to a step, pending or decided.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApprovalState {
    pub source: ApprovalSource,
    /// The application's own approval reference (for `source: action`).
    #[serde(default)]
    pub reference: Option<String>,
    /// What the approver is asked.
    pub prompt: String,
    pub requested_at: DateTime<Utc>,
    /// How often the owner was asked again since `requested_at`.
    #[serde(default)]
    pub reminders: u32,
    #[serde(default)]
    pub decision: Option<ApprovalDecisionRecord>,
}

/// The record of one step within one run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StepRun {
    pub run_id: WorkflowRunId,
    pub step_id: String,
    /// Order in which steps of the run were first started (0-based).
    pub seq: u32,
    pub status: StepStatus,
    /// Attempts started (actions); 1 for control steps.
    pub attempts: u32,
    /// Times the step was found interrupted at startup.
    pub interruptions: u32,
    /// What the step ran with (rendered action parameters, evaluated condition, ...).
    pub input: Option<Value>,
    pub output: Option<Value>,
    pub error: Option<String>,
    pub approval: Option<ApprovalState>,
    /// When the step is next due (retry, delay end, timeout).
    pub wake_at: Option<DateTime<Utc>>,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}
