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

/// What set a change in motion on the actor's behalf: an automation, the
/// background worker, the planner, an agent run. Recorded next to the
/// [`Actor`] in the status history and in event payloads (`"origin"`), so a
/// history can say "the system, for automation X" and a loop guard can
/// recognise events caused by its own work.
///
/// Form: `<kind>` or `<kind>:<id>`, where `kind` is lowercase ASCII letters,
/// digits and `_`, and `id` is ASCII letters, digits and `-_.:`; at most 128
/// characters in all. JSON form: the plain string (`"automation:<id>"`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Origin(String);

impl Origin {
    pub const MAX_LEN: usize = 128;

    /// A validated origin. See the type's documentation for the form.
    pub fn new(origin: impl Into<String>) -> Result<Self, CoreError> {
        let origin = origin.into();
        let (kind, id) = match origin.split_once(':') {
            Some((kind, id)) => (kind, Some(id)),
            None => (origin.as_str(), None),
        };
        let kind_ok = !kind.is_empty()
            && kind
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        let id_ok = id.is_none_or(|id| {
            !id.is_empty()
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.:".contains(&b))
        });
        if origin.len() > Self::MAX_LEN || !kind_ok || !id_ok {
            return Err(CoreError::Invalid(format!(
                "invalid origin {origin:?}: expected `<kind>` or `<kind>:<id>` of at most {} characters",
                Self::MAX_LEN
            )));
        }
        Ok(Self(origin))
    }

    /// `automation:<id>`: a workflow run of the automation engine.
    pub fn automation(id: impl fmt::Display) -> Self {
        Self::tagged("automation", id)
    }

    /// `run:<id>`: an agent run.
    pub fn run(id: impl fmt::Display) -> Self {
        Self::tagged("run", id)
    }

    /// `worker`: the background work loop.
    pub fn worker() -> Self {
        Self("worker".to_string())
    }

    /// `planner`: the planning engine.
    pub fn planner() -> Self {
        Self("planner".to_string())
    }

    /// `<kind>:<id>`, falling back to the bare kind when `id` would not be a
    /// valid origin id (ids are uuids in practice, which always are).
    fn tagged(kind: &'static str, id: impl fmt::Display) -> Self {
        Self::new(format!("{kind}:{id}")).unwrap_or_else(|_| Self(kind.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The part before the first `:` (`automation`, `worker`, ...).
    pub fn kind(&self) -> &str {
        self.0.split_once(':').map_or(self.0.as_str(), |(k, _)| k)
    }

    /// The part after the first `:`, if any.
    pub fn id(&self) -> Option<&str> {
        self.0.split_once(':').map(|(_, id)| id)
    }
}

impl TryFrom<String> for Origin {
    type Error = CoreError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<Origin> for String {
    fn from(origin: Origin) -> Self {
        origin.0
    }
}

impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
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
