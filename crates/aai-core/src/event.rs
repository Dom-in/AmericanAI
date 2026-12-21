//! In-process event bus.
//!
//! Subsystems publish domain events; the desktop UI, the audit log, automation
//! triggers and (later) the Bridge subscribe. The bus is a bounded tokio
//! broadcast channel: publishing never blocks, and a slow subscriber lags and is
//! told how many events it missed rather than stalling the system.
//!
//! Durable history lives in the storage layer's event log, not here.

use crate::id::EventId;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

/// Coarse event categories. Kept as an enum (not free strings) so producers and
/// consumers agree at compile time; details travel in `payload`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    CompanyCreated,
    CompanyUpdated,
    CompanyDeleted,
    DepartmentCreated,
    DepartmentDeleted,
    EmployeeHired,
    EmployeeUpdated,
    EmployeeStatusChanged,
    EmployeeRetired,
    ProjectCreated,
    ProjectUpdated,
    TaskCreated,
    TaskStatusChanged,
    TaskAssigned,
    AccountConnected,
    AccountUpdated,
    AccountRemoved,
    AccountHealthChanged,
    ModelsDiscovered,
    ModelRequestCompleted,
    ModelFallback,
    SettingsChanged,
    EmergencyStop,
    EmergencyResume,
    /// After an emergency stop: a paired device did not confirm it, or part
    /// of it could not be recorded. The summary is written for the owner.
    DeviceStopIncomplete,
    // Agent runtime
    AgentStarted,
    AgentResumed,
    AgentStatusChanged,
    AgentCompleted,
    AgentFailed,
    AgentPaused,
    AgentBlocked,
    AgentRequestedHelp,
    /// A structured handover report was persisted.
    AgentHandover,
    /// The agent's work moved to a different account or model.
    AgentModelSwitched,
    /// An interrupted run was found at startup and prepared for safe resumption.
    AgentRecovered,
    /// The runtime saw a run repeat the same tool call with the same result:
    /// payload `stage` is `warned` (a note was added to the conversation) or
    /// `parked` (the run was blocked for a person to look at).
    AgentLoopDetected,
    /// Text from a file, a page or a tool tries to give the employee who read
    /// it orders. The text is not in the payload.
    OrdersInContent,
    ManagerReassigned,
    // Work management
    TaskUpdated,
    TaskCommented,
    /// A task reached its company's re-delegation cap and was handed to the
    /// owner instead of being passed on again.
    TaskDelegationCapped,
    MilestoneCreated,
    MilestoneReached,
    // Automation
    WorkflowTriggered,
    WorkflowCompleted,
    WorkflowFailed,
    /// An automation run is held until a person approves or rejects its step.
    WorkflowNeedsApproval,
    // Notifications
    /// An owner notification was recorded. The payload carries ids, kind and
    /// severity only, never the notification's title or body.
    NotificationCreated,
    // Budgets (aai-budget)
    BudgetWarning,
    BudgetBlocked,
    BudgetIncidentResolved,
    // Pauses (aai-org)
    WorkPaused,
    WorkResumed,
    // Scoped approvals (aai-security grants)
    GrantCreated,
    GrantRevoked,
    // Model catalogue and staffing
    CatalogModelsAdded,
    StaffingChanged,
    BossProposalCreated,
    StaffProposalCreated,
    // Undo
    FilesRestored,
    // Repositories, CI and project setup
    RepoSynced,
    RepoSyncConflict,
    CiStatusChanged,
    ProjectDetected,
    PrereqMissingChanged,
    PrereqInstallStatus,
    // Integrations
    ExternalAgentStatusChanged,
    OwnerLinkStatusChanged,
    CheckupCompleted,
    // The owner's conversations with employees (aai-app `team_chat`). Payloads
    // carry ids only, never what a message says.
    MessagePosted,
    /// A message was edited or deleted (payload `change`).
    MessageUpdated,
    /// The owner's unread count in a conversation changed (read, or marked unread).
    MessagesRead,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    pub id: EventId,
    pub kind: EventKind,
    pub at: DateTime<Utc>,
    /// Human-readable one-liner for activity feeds.
    pub summary: String,
    /// Structured details (entity ids etc.).
    pub payload: serde_json::Value,
}

impl Event {
    pub fn new(kind: EventKind, summary: impl Into<String>, payload: serde_json::Value) -> Self {
        Self {
            id: EventId::new(),
            kind,
            at: crate::now(),
            summary: summary.into(),
            payload,
        }
    }
}

#[derive(Clone)]
pub struct EventBus {
    tx: broadcast::Sender<Event>,
}

impl EventBus {
    pub fn new(capacity: usize) -> Self {
        let (tx, _) = broadcast::channel(capacity.max(16));
        Self { tx }
    }

    /// Publish an event. Having no subscribers is normal and not an error.
    pub fn publish(&self, event: Event) {
        tracing::debug!(kind = ?event.kind, summary = %event.summary, "event");
        let _ = self.tx.send(event);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.tx.subscribe()
    }
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new(1024)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn subscribers_receive_published_events() {
        let bus = EventBus::new(16);
        let mut rx = bus.subscribe();
        bus.publish(Event::new(
            EventKind::CompanyCreated,
            "created",
            serde_json::json!({"n": 1}),
        ));
        let got = rx.recv().await.unwrap();
        assert_eq!(got.kind, EventKind::CompanyCreated);
        assert_eq!(got.payload["n"], 1);
    }

    #[test]
    fn publishing_without_subscribers_is_fine() {
        EventBus::new(16).publish(Event::new(
            EventKind::SettingsChanged,
            "x",
            serde_json::Value::Null,
        ));
    }
}
