//! Principals: WHO did something.
//!
//! # The human boundary
//!
//! [`Actor::Human`] wraps a [`HumanActor`], and a `HumanActor` has no public
//! constructor, no `Default` and no `Deserialize`. The only way to obtain one
//! is [`crate::Session::actor`], and a [`crate::Session`] is only ever built
//! inside this crate's `sessions` module after a password check, a valid
//! session token, or the explicit unlocked mode. Those entry points live on
//! [`crate::SessionAuthority`], which the process can obtain exactly once.
//!
//! Consequence: code that holds only an employee or agent context (ids,
//! strings, JSON from a model) cannot produce a human actor, so it cannot pass
//! any check that requires one. "Only a real human action may approve" is a
//! property of the types, not a convention.
//!
//! ```compile_fail
//! use aai_security::{Actor, HumanActor};
//! // No constructor: the fields are private to aai-security.
//! let forged = Actor::Human(HumanActor { user_id: todo!(), role: todo!() });
//! ```
//!
//! ```compile_fail
//! use aai_security::HumanActor;
//! // Not deserialisable: a JSON payload cannot become a human actor.
//! let forged: HumanActor = serde_json::from_str("{}").unwrap();
//! ```
//!
//! ```compile_fail
//! use aai_security::Session;
//! // Sessions cannot be built by hand either.
//! let forged = Session { id: todo!() };
//! ```
//!
//! The non-human variants are freely constructible, and that is the point:
//!
//! ```
//! use aai_security::Actor;
//! let agent = Actor::Employee(aai_core::id::EmployeeId::new());
//! assert!(!agent.is_human());
//! assert!(!Actor::System.is_human());
//! ```

use crate::ids::{SessionId, UserId};
use crate::roles::{CompanyScope, Role};
use aai_core::id::{DeviceId, EmployeeId};
use chrono::{DateTime, Utc};
use serde::Serialize;

/// How the session behind a human actor was established.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthStrength {
    /// `AuthMode::Unlocked`: no password exists; the person at the keyboard is the owner.
    Unlocked,
    /// A password or PIN was verified.
    Password,
    /// A verified button press from the owner's paired phone (aai-ownerlink).
    /// Made only by [`crate::SessionAuthority::owner_channel_actor`]; the
    /// permission check lets it decide held actions below Critical and
    /// nothing else.
    PairedChannel,
    /// A message from a person paired over a chat service (the owner's
    /// Discord bot, aai-ownerlink). Made only by
    /// [`crate::SessionAuthority::owner_chat_actor`]; the permission check
    /// lets it read tasks, write to employees, create tasks and pause work,
    /// and nothing else. It decides no approval.
    PairedChat,
}

impl AuthStrength {
    /// Not at the desk: cannot enter a password again.
    pub fn is_remote(self) -> bool {
        matches!(self, Self::PairedChannel | Self::PairedChat)
    }
}

/// Proof that a verified session of a human user stands behind an action.
/// See the module documentation for why this cannot be forged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HumanActor {
    user_id: UserId,
    session_id: SessionId,
    role: Role,
    scope: CompanyScope,
    auth: AuthStrength,
    last_auth_at: DateTime<Utc>,
}

impl HumanActor {
    /// Crate-private on purpose. Called only by `Session::actor`.
    pub(crate) fn new(
        user_id: UserId,
        session_id: SessionId,
        role: Role,
        scope: CompanyScope,
        auth: AuthStrength,
        last_auth_at: DateTime<Utc>,
    ) -> Self {
        Self {
            user_id,
            session_id,
            role,
            scope,
            auth,
            last_auth_at,
        }
    }

    pub fn user_id(&self) -> UserId {
        self.user_id
    }
    pub fn session_id(&self) -> SessionId {
        self.session_id
    }
    pub fn role(&self) -> Role {
        self.role
    }
    pub fn scope(&self) -> &CompanyScope {
        &self.scope
    }
    pub fn auth(&self) -> AuthStrength {
        self.auth
    }
    /// When the password was last verified for this session.
    pub fn last_auth_at(&self) -> DateTime<Utc> {
        self.last_auth_at
    }
}

/// Who is performing an action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Actor {
    /// A local human user, proven by a verified session.
    Human(HumanActor),
    /// An AI employee.
    Employee(EmployeeId),
    /// The application itself (schedulers, startup recovery, the event recorder).
    System,
    /// A paired remote device (authenticated by `aai-bridge`).
    Device(DeviceId),
}

impl Actor {
    pub fn is_human(&self) -> bool {
        matches!(self, Actor::Human(_))
    }

    pub fn human(&self) -> Option<&HumanActor> {
        match self {
            Actor::Human(h) => Some(h),
            _ => None,
        }
    }

    pub fn kind(&self) -> ActorKind {
        match self {
            Actor::Human(_) => ActorKind::Human,
            Actor::Employee(_) => ActorKind::Employee,
            Actor::System => ActorKind::System,
            Actor::Device(_) => ActorKind::Device,
        }
    }

    /// The plain description stored in the audit trail.
    pub fn to_ref(&self) -> ActorRef {
        ActorRef::from(self)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ActorKind {
    Human,
    Employee,
    System,
    Device,
}

impl ActorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ActorKind::Human => "human",
            ActorKind::Employee => "employee",
            ActorKind::System => "system",
            ActorKind::Device => "device",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        [
            ActorKind::Human,
            ActorKind::Employee,
            ActorKind::System,
            ActorKind::Device,
        ]
        .into_iter()
        .find(|k| k.as_str() == s)
    }
}

/// A record of who acted, as stored in and read from the audit trail.
///
/// It grants nothing: [`crate::authorize`] takes an [`Actor`], never an
/// `ActorRef`. Even so, a *human* reference can only be made from a real
/// [`Actor::Human`] (or read back from the database by this crate), so other
/// crates cannot write audit rows that claim a human did something.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ActorRef {
    kind: ActorKind,
    id: Option<String>,
    session_id: Option<String>,
}

impl ActorRef {
    pub fn employee(id: EmployeeId) -> Self {
        Self {
            kind: ActorKind::Employee,
            id: Some(id.to_string()),
            session_id: None,
        }
    }

    pub fn system() -> Self {
        Self {
            kind: ActorKind::System,
            id: None,
            session_id: None,
        }
    }

    pub fn device(id: DeviceId) -> Self {
        Self {
            kind: ActorKind::Device,
            id: Some(id.to_string()),
            session_id: None,
        }
    }

    /// Rebuild from stored columns. Crate-private.
    pub(crate) fn from_stored(
        kind: ActorKind,
        id: Option<String>,
        session_id: Option<String>,
    ) -> Self {
        Self {
            kind,
            id,
            session_id,
        }
    }

    pub fn kind(&self) -> ActorKind {
        self.kind
    }
    pub fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }
    pub fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }
}

impl From<&Actor> for ActorRef {
    fn from(a: &Actor) -> Self {
        match a {
            Actor::Human(h) => Self {
                kind: ActorKind::Human,
                id: Some(h.user_id.to_string()),
                session_id: Some(h.session_id.to_string()),
            },
            Actor::Employee(id) => Self::employee(*id),
            Actor::System => Self::system(),
            Actor::Device(id) => Self::device(*id),
        }
    }
}
