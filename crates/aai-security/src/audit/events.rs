//! Copies security-relevant domain events from the [`EventBus`] into the
//! audit trail.
//!
//! Domain crates publish events; they do not all call the audit log. This
//! recorder makes sure the events that matter for security are in the
//! tamper-evident trail regardless.
//!
//! # Which events
//!
//! | Event kinds | Why |
//! |---|---|
//! | `EmergencyStop`, `EmergencyResume` | the user's kill switch |
//! | `AccountConnected`, `AccountUpdated`, `AccountRemoved` | credentials changed |
//! | `SettingsChanged` | configuration, possibly security-relevant |
//! | `CompanyCreated`, `CompanyUpdated`, `CompanyDeleted` | company policy (approval policy, allowed tools) lives on the company |
//! | `EmployeeHired`, `EmployeeUpdated`, `EmployeeRetired`, `ManagerReassigned` | who exists, what they may do, who can approve for them |
//! | `OrdersInContent` | someone may be trying to steer an employee through a file, a page or a tool |
//! | `AgentLoopDetected`, `TaskDelegationCapped` | runaway protection stepped in: a run was warned or parked, a task was handed to the owner |
//!
//! Everything else (task traffic, model requests, agent lifecycle) is
//! operational and stays in the ordinary event log.
//!
//! # Limits
//!
//! * Events carry no actor, so entries are attributed to `System` and the
//!   event id is kept in the details. See the crate README: "EventKind
//!   variants and fields we wish existed".
//! * An entry that cannot be written (after the retries in
//!   [`AuditLog::record`]) is logged at error level and an
//!   `audit.records_lost` marker naming it is put in the trail, so
//!   [`AuditLog::verify_chain`] reports the gap.
//! * The bus is lossy for slow subscribers. When events were missed, an
//!   `audit.events_missed` entry records how many; the events themselves are
//!   still in the durable event log (`aai_storage::EventLog`).

use super::log::AuditLog;
use super::{AuditEntry, AuditOutcome};
use crate::actor::ActorRef;
use aai_core::{Event, EventBus, EventKind, RiskLevel};
use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;
use tokio::task::JoinHandle;

/// Payload marker for events this crate publishes itself, so they are not
/// recorded twice (the originating call already wrote a precise entry).
pub const SELF_SOURCE: &str = "aai-security";

/// The risk recorded for an event kind, or `None` when the kind is not
/// security-relevant and is not recorded.
///
/// An allow-list on purpose: a kind added to `aai-core` later is ignored
/// until someone decides it belongs here.
pub fn recorded_risk(kind: EventKind) -> Option<RiskLevel> {
    match kind {
        EventKind::EmergencyStop | EventKind::EmergencyResume => Some(RiskLevel::High),
        EventKind::AccountConnected | EventKind::AccountUpdated | EventKind::AccountRemoved => {
            Some(RiskLevel::Critical)
        }
        EventKind::SettingsChanged => Some(RiskLevel::Medium),
        EventKind::CompanyCreated | EventKind::CompanyUpdated => Some(RiskLevel::Medium),
        EventKind::CompanyDeleted => Some(RiskLevel::High),
        EventKind::EmployeeHired | EventKind::EmployeeUpdated | EventKind::ManagerReassigned => {
            Some(RiskLevel::Medium)
        }
        EventKind::EmployeeRetired => Some(RiskLevel::High),
        EventKind::OrdersInContent => Some(RiskLevel::Medium),
        EventKind::AgentLoopDetected | EventKind::TaskDelegationCapped => Some(RiskLevel::Medium),
        _ => None,
    }
}

fn kind_name(kind: EventKind) -> String {
    match serde_json::to_value(kind) {
        Ok(Value::String(s)) => s,
        _ => format!("{kind:?}"),
    }
}

fn id_field<T: std::str::FromStr>(payload: &Value, key: &str) -> Option<T> {
    payload
        .get(key)
        .and_then(Value::as_str)
        .and_then(|s| s.parse().ok())
}

/// The audit entry for an event, or `None` when it is not recorded.
pub fn entry_for(event: &Event) -> Option<AuditEntry> {
    let risk = recorded_risk(event.kind)?;
    if event.payload.get("source").and_then(Value::as_str) == Some(SELF_SOURCE) {
        return None;
    }
    let mut entry = AuditEntry::custom(
        ActorRef::system(),
        format!("event.{}", kind_name(event.kind)),
        "event",
        AuditOutcome::Allowed,
    )
    .with_resource_id(event.id.to_string())
    .with_risk(risk)
    .with_reason(event.summary.clone())
    .with_details(json!({ "event_at": event.at, "payload": event.payload }));
    entry.company_id = id_field(&event.payload, "company_id");
    entry.task_id = id_field(&event.payload, "task_id");
    entry.run_id = id_field(&event.payload, "run_id");
    Some(entry)
}

/// Subscribe to `bus` and record security-relevant events until the bus is
/// dropped. Subscribes before returning, so events published after this call
/// are seen. Abort the returned handle to stop earlier.
pub fn spawn_event_recorder(audit: AuditLog, bus: &EventBus) -> JoinHandle<()> {
    let mut rx = bus.subscribe();
    tokio::spawn(async move {
        loop {
            let entry = match rx.recv().await {
                Ok(event) => entry_for(&event),
                Err(RecvError::Lagged(missed)) => Some(
                    AuditEntry::custom(
                        ActorRef::system(),
                        "audit.events_missed",
                        "event",
                        AuditOutcome::Failed,
                    )
                    .with_risk(RiskLevel::Medium)
                    .with_reason("the audit recorder fell behind the event bus")
                    .with_details(json!({ "missed": missed })),
                ),
                Err(RecvError::Closed) => break,
            };
            if let Some(entry) = entry
                && let Err(e) = audit.record(entry.clone()).await
            {
                // Nowhere to return this to: the publisher is long gone. The
                // loss is logged and marked in the trail itself, now if
                // possible, otherwise ahead of the next entry written.
                audit.note_lost(&entry, &e);
                if let Err(e) = audit.flush_lost().await {
                    tracing::error!(error = %e, "could not write the audit gap marker yet; it will be written ahead of the next entry");
                }
            }
        }
    })
}
