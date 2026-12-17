//! Kanban presentation: columns, phases and custom statuses.
//!
//! The thirteen core [`TaskStatus`] values stay the only thing rules look at.
//! A board column is a *view* of one core status: either the status itself,
//! a phase of work in progress ("researching", "developing"), or a
//! company-defined [`CustomStatus`] that maps onto a core status.

use crate::ids::CustomStatusId;
use crate::model::Task;
use crate::status::TaskStatus;
use aai_core::id::CompanyId;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Phases of InProgress work that have a built-in column.
pub const BUILTIN_PHASES: [&str; 2] = ["researching", "developing"];

/// Identifies a board column.
///
/// JSON form: `{"kind":"core","value":"in_progress"}`,
/// `{"kind":"phase","value":"researching"}`, `{"kind":"custom","value":"<uuid>"}`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum ColumnKey {
    /// A core status.
    Core(TaskStatus),
    /// InProgress work in the named phase.
    Phase(String),
    /// A company-defined column.
    Custom(CustomStatusId),
}

impl std::fmt::Display for ColumnKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ColumnKey::Core(s) => write!(f, "{s}"),
            ColumnKey::Phase(p) => write!(f, "{p}"),
            ColumnKey::Custom(id) => write!(f, "custom column {id}"),
        }
    }
}

/// A company-defined Kanban column mapped onto a core status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomStatus {
    pub id: CustomStatusId,
    pub company: CompanyId,
    pub name: String,
    /// Free-form colour token for the UI (e.g. "#7c3aed"). May be empty.
    pub colour: String,
    /// The core status a task in this column really has.
    pub maps_to: TaskStatus,
    /// Position among all columns; built-in columns sit at 100, 200, ... 1500.
    pub order: i64,
    pub created_at: DateTime<Utc>,
}

/// One column of the board, built-in or custom.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardColumn {
    pub key: ColumnKey,
    pub name: String,
    pub colour: Option<String>,
    /// The core status tasks in this column have.
    pub maps_to: TaskStatus,
    /// The phase tasks in this column carry (phase columns only).
    pub phase: Option<String>,
    pub order: i64,
    pub builtin: bool,
}

/// The built-in columns in the owner's order: Backlog, Planned, Ready,
/// Assigned, In Progress, Researching, Developing, Testing, Reviewing,
/// Blocked, Waiting, Paused, Completed, Failed, Cancelled. Orders are
/// 100, 200, ... so custom columns can be placed between them.
pub fn builtin_columns() -> Vec<BoardColumn> {
    use TaskStatus::*;
    let core = |s: TaskStatus, name: &str| (ColumnKey::Core(s), name.to_string(), s, None);
    let phase = |p: &str, name: &str| {
        (
            ColumnKey::Phase(p.to_string()),
            name.to_string(),
            InProgress,
            Some(p.to_string()),
        )
    };
    [
        core(Backlog, "Backlog"),
        core(Planned, "Planned"),
        core(Ready, "Ready"),
        core(Assigned, "Assigned"),
        core(InProgress, "In Progress"),
        phase("researching", "Researching"),
        phase("developing", "Developing"),
        core(Testing, "Testing"),
        core(Reviewing, "Reviewing"),
        core(Blocked, "Blocked"),
        core(Waiting, "Waiting"),
        core(Paused, "Paused"),
        core(Completed, "Completed"),
        core(Failed, "Failed"),
        core(Cancelled, "Cancelled"),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (key, name, maps_to, phase))| BoardColumn {
        key,
        name,
        colour: None,
        maps_to,
        phase,
        order: (i as i64 + 1) * 100,
        builtin: true,
    })
    .collect()
}

/// Built-in and custom columns merged into display order: by `order`, a
/// built-in column before a custom one of the same order, then by name.
pub fn merge_columns(custom: &[CustomStatus]) -> Vec<BoardColumn> {
    let mut columns = builtin_columns();
    columns.extend(custom.iter().map(|c| BoardColumn {
        key: ColumnKey::Custom(c.id),
        name: c.name.clone(),
        colour: (!c.colour.is_empty()).then(|| c.colour.clone()),
        maps_to: c.maps_to,
        phase: None,
        order: c.order,
        builtin: false,
    }));
    columns.sort_by(|a, b| {
        a.order
            .cmp(&b.order)
            .then(b.builtin.cmp(&a.builtin))
            .then_with(|| a.name.cmp(&b.name))
    });
    columns
}

/// Normalise a phase label: trimmed, and lower-cased when it names a built-in
/// phase so "Researching" and "researching" land in the same column.
pub fn normalize_phase(label: &str) -> Option<String> {
    let trimmed = label.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_lowercase();
    Some(if BUILTIN_PHASES.contains(&lower.as_str()) {
        lower
    } else {
        trimmed.to_string()
    })
}

/// The column a task is shown in: its custom column if it has one, the phase
/// column for InProgress work in a built-in phase, otherwise its core status.
/// (A user-defined phase label has no column of its own; it is shown as a
/// badge on the In Progress card.)
pub fn column_of(task: &Task) -> ColumnKey {
    if let Some(custom) = task.custom_status {
        return ColumnKey::Custom(custom);
    }
    match (&task.phase, task.status) {
        (Some(p), TaskStatus::InProgress) if BUILTIN_PHASES.contains(&p.as_str()) => {
            ColumnKey::Phase(p.clone())
        }
        _ => ColumnKey::Core(task.status),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_columns_follow_the_owners_list_and_cover_every_core_status() {
        let cols = builtin_columns();
        let names: Vec<&str> = cols.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Backlog",
                "Planned",
                "Ready",
                "Assigned",
                "In Progress",
                "Researching",
                "Developing",
                "Testing",
                "Reviewing",
                "Blocked",
                "Waiting",
                "Paused",
                "Completed",
                "Failed",
                "Cancelled"
            ]
        );
        for s in TaskStatus::ALL {
            assert_eq!(
                cols.iter().filter(|c| c.key == ColumnKey::Core(s)).count(),
                1,
                "{s}"
            );
        }
        for c in cols.iter().filter(|c| c.phase.is_some()) {
            assert_eq!(c.maps_to, TaskStatus::InProgress);
        }
    }

    #[test]
    fn custom_columns_slot_in_by_order() {
        let custom = CustomStatus {
            id: CustomStatusId::new(),
            company: CompanyId::new(),
            name: "Design review".into(),
            colour: "#123456".into(),
            maps_to: TaskStatus::Reviewing,
            order: 850,
            created_at: Utc::now(),
        };
        let cols = merge_columns(std::slice::from_ref(&custom));
        let i = cols
            .iter()
            .position(|c| c.key == ColumnKey::Custom(custom.id))
            .unwrap();
        assert_eq!(cols[i - 1].name, "Testing");
        assert_eq!(cols[i + 1].name, "Reviewing");
        assert_eq!(cols[i].colour.as_deref(), Some("#123456"));
        assert!(!cols[i].builtin);
    }

    #[test]
    fn phase_labels_normalise() {
        assert_eq!(
            normalize_phase("  Researching "),
            Some("researching".into())
        );
        assert_eq!(
            normalize_phase("Pair Programming"),
            Some("Pair Programming".into())
        );
        assert_eq!(normalize_phase("   "), None);
    }

    #[test]
    fn column_keys_have_a_stable_json_form() {
        let v = serde_json::to_value(ColumnKey::Core(TaskStatus::InProgress)).unwrap();
        assert_eq!(
            v,
            serde_json::json!({"kind": "core", "value": "in_progress"})
        );
        let v = serde_json::to_value(ColumnKey::Phase("researching".into())).unwrap();
        assert_eq!(
            v,
            serde_json::json!({"kind": "phase", "value": "researching"})
        );
    }
}
