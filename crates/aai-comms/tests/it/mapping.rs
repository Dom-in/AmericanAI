use aai_comms::{NewNotification, NotificationKind, Severity, notification_for_event};
use aai_core::id::{AccountId, CompanyId, EmployeeId, ProjectId, TaskId};
use aai_core::{Event, EventKind};
use serde_json::{Value, json};

mod system;
mod work;

fn map(kind: EventKind, summary: &str, payload: Value) -> Option<NewNotification> {
    notification_for_event(&Event::new(kind, summary, payload))
}

fn must(kind: EventKind, summary: &str, payload: Value) -> NewNotification {
    map(kind, summary, payload).unwrap_or_else(|| panic!("{kind:?} should notify"))
}
