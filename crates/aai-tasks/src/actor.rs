//! Who did it. Every mutation of the task engine is attributed to an
//! [`Actor`], recorded in the status history and in event payloads.

use aai_core::CoreError;
use aai_core::id::{EmployeeId, TaskId};
use serde::{Deserialize, Serialize};
use std::fmt;

/// The originator of a change.
///
/// JSON form: `{"kind":"owner"}`, `{"kind":"employee","id":"<uuid>"}`,
/// `{"kind":"system"}`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum Actor {
    /// The human who owns the company.
    Owner,
    /// One of the company's AI employees.
    Employee(EmployeeId),
    /// The engine itself or an unattributed caller. The default.
    #[default]
    System,
}

impl Actor {
    pub fn employee(self) -> Option<EmployeeId> {
        match self {
            Actor::Employee(id) => Some(id),
            Actor::Owner | Actor::System => None,
        }
    }
}

impl fmt::Display for Actor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Actor::Owner => f.write_str("the owner"),
            Actor::Employee(id) => write!(f, "employee {id}"),
            Actor::System => f.write_str("the system"),
        }
    }
}

/// The application's answer to "may this actor do that?", implemented over
/// the org chart. This crate only knows the question.
#[async_trait::async_trait]
pub trait AuthorityView: Send + Sync {
    /// Whether `actor` may let `task` start although one of its dependencies
    /// is not complete. Never asked for [`Actor::Owner`], who always may.
    async fn may_override_dependencies(
        &self,
        actor: Actor,
        task: TaskId,
    ) -> Result<bool, CoreError>;
}
