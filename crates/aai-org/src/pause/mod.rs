//! Scoped pause: hold new work for one employee, one department or one company.
//!
//! A pause is separate from the global emergency stop and from employment
//! status. It changes no task, run or status: the worker checks
//! [`OrgService::is_paused`](crate::OrgService::is_paused) before it picks up
//! new work and leaves the rest alone, so resuming continues exactly where
//! work stopped. Nothing is discarded.
//!
//! Scope rules:
//!
//! * an **employee** pause holds that employee;
//! * a **department** pause holds every employee of that department and of
//!   every department below it (the `parent_id` tree, at check time, so a
//!   department moved under a paused one is held too);
//! * a **company** pause holds every employee of the company.
//!
//! Pauses stack: an employee is paused while any pause covering them is
//! active, and resuming one scope does not lift another (resuming a
//! department leaves an employee pause inside it in place).
//!
//! Only a person may pause or resume ([`require_human`]): an AI employee, the
//! system or a paired device is refused, whatever it claims.

mod repo;
mod service;

/// The SQL behind [`OrgService::is_paused`](crate::OrgService::is_paused),
/// exposed for query-plan tests.
pub use repo::SELECT_PAUSE_FOR_EMPLOYEE as IS_PAUSED_SQL;
pub use service::MAX_PAUSE_HISTORY;
pub(crate) use service::hold_in;

use crate::error::{OrgError, OrgResult};
use aai_core::id::{CompanyId, DepartmentId, EmployeeId};
use aai_security::{Actor, CompanyScope, Role};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fmt;

/// Longest accepted pause reason or resume note, in characters.
pub const MAX_PAUSE_TEXT: usize = 500;

/// What a pause covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum PauseScope {
    Company(CompanyId),
    /// The department and every department below it.
    Department(DepartmentId),
    Employee(EmployeeId),
}

impl PauseScope {
    /// The stored `scope_kind`.
    pub fn kind_str(self) -> &'static str {
        match self {
            Self::Company(_) => "company",
            Self::Department(_) => "department",
            Self::Employee(_) => "employee",
        }
    }

    /// The stored `scope_id`.
    pub fn id_string(self) -> String {
        match self {
            Self::Company(id) => id.to_string(),
            Self::Department(id) => id.to_string(),
            Self::Employee(id) => id.to_string(),
        }
    }
}

impl fmt::Display for PauseScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.kind_str(), self.id_string())
    }
}

/// The person behind a pause, resume or settings change: the verified user
/// and the session they acted in. Only built from an [`Actor::Human`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActingHuman {
    pub user_id: String,
    pub session_id: String,
}

/// One pause, active or resumed. Serialises to an audit-ready record: who,
/// what scope, why and when, for both the pause and the resume.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PauseRecord {
    pub id: String,
    pub company_id: CompanyId,
    pub scope: PauseScope,
    pub reason: String,
    pub paused_by: ActingHuman,
    pub paused_at: DateTime<Utc>,
    pub resumed_by: Option<ActingHuman>,
    pub resumed_at: Option<DateTime<Utc>>,
    /// Empty unless the person resuming left a note.
    pub resume_note: String,
}

impl PauseRecord {
    pub fn is_active(&self) -> bool {
        self.resumed_at.is_none()
    }

    /// Why an employee covered by this pause must not start new work.
    pub fn as_reason(&self) -> PauseReason {
        PauseReason {
            pause_id: self.id.clone(),
            scope: self.scope,
            reason: self.reason.clone(),
            since: self.paused_at,
            by: self.paused_by.clone(),
        }
    }
}

/// Answer of [`OrgService::is_paused`](crate::OrgService::is_paused): the
/// active pause that holds an employee. When several apply, the broadest
/// (company, then department, then employee; oldest first) is reported.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PauseReason {
    pub pause_id: String,
    pub scope: PauseScope,
    pub reason: String,
    pub since: DateTime<Utc>,
    pub by: ActingHuman,
}

/// Accept `actor` for an owner-only change in `company`, or refuse.
///
/// This is the type-level floor (a person with write access to the company).
/// The command layer still runs its own `SecurityService::require` check and
/// records the audit entry (see `PAUSE_WIRING.md`).
pub fn require_human(actor: &Actor, company: CompanyId, what: &str) -> OrgResult<ActingHuman> {
    let Some(human) = actor.human() else {
        return Err(OrgError::PermissionDenied(format!(
            "only a person can {what}; a {} actor cannot",
            actor.kind().as_str()
        )));
    };
    permit_role(human.role(), human.scope(), company, what)?;
    Ok(ActingHuman {
        user_id: human.user_id().to_string(),
        session_id: human.session_id().to_string(),
    })
}

/// The role and company-scope part of [`require_human`], separate so it can be
/// tested without a session.
pub(crate) fn permit_role(
    role: Role,
    scope: &CompanyScope,
    company: CompanyId,
    what: &str,
) -> OrgResult<()> {
    if role == Role::Viewer {
        return Err(OrgError::PermissionDenied(format!(
            "a viewer cannot {what}"
        )));
    }
    if !scope.contains(company) {
        return Err(OrgError::PermissionDenied(format!(
            "you do not have access to this company, so you cannot {what}"
        )));
    }
    Ok(())
}

/// Trim and bound a free-text field. `required` rejects blank input.
pub(crate) fn pause_text(field: &str, value: &str, required: bool) -> OrgResult<String> {
    let trimmed = value.trim();
    if required && trimmed.is_empty() {
        return Err(OrgError::Invalid(format!("{field} must not be empty")));
    }
    if trimmed.chars().count() > MAX_PAUSE_TEXT {
        return Err(OrgError::Invalid(format!(
            "{field} is too long (at most {MAX_PAUSE_TEXT} characters)"
        )));
    }
    Ok(trimmed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_human_actors_are_refused() {
        let company = CompanyId::new();
        for actor in [
            Actor::Employee(EmployeeId::new()),
            Actor::System,
            Actor::Device(aai_core::id::DeviceId::new()),
        ] {
            let err = require_human(&actor, company, "pause work").unwrap_err();
            assert!(matches!(err, OrgError::PermissionDenied(_)), "{err}");
            assert!(err.to_string().contains("only a person"), "{err}");
        }
    }

    #[test]
    fn viewers_and_out_of_scope_users_are_refused() {
        let company = CompanyId::new();
        let other = CompanyId::new();
        assert!(permit_role(Role::Owner, &CompanyScope::All, company, "x").is_ok());
        assert!(permit_role(Role::Member, &CompanyScope::only([company]), company, "x").is_ok());
        let viewer = permit_role(Role::Viewer, &CompanyScope::All, company, "x").unwrap_err();
        assert!(matches!(viewer, OrgError::PermissionDenied(_)));
        let outside =
            permit_role(Role::Manager, &CompanyScope::only([other]), company, "x").unwrap_err();
        assert!(matches!(outside, OrgError::PermissionDenied(_)));
        let none = permit_role(Role::Admin, &CompanyScope::only([]), company, "x").unwrap_err();
        assert!(matches!(none, OrgError::PermissionDenied(_)));
    }

    #[test]
    fn text_is_trimmed_and_bounded() {
        assert_eq!(pause_text("reason", "  hold  ", true).unwrap(), "hold");
        assert!(pause_text("reason", "   ", true).is_err());
        assert_eq!(pause_text("note", "  ", false).unwrap(), "");
        let long = "x".repeat(MAX_PAUSE_TEXT + 1);
        assert!(pause_text("reason", &long, true).is_err());
        assert!(pause_text("reason", &"é".repeat(MAX_PAUSE_TEXT), true).is_ok());
    }

    #[test]
    fn scope_serialises_as_kind_and_id() {
        let id = EmployeeId::new();
        let v = serde_json::to_value(PauseScope::Employee(id)).unwrap();
        assert_eq!(v["kind"], "employee");
        assert_eq!(v["id"], id.to_string());
        let back: PauseScope = serde_json::from_value(v).unwrap();
        assert_eq!(back, PauseScope::Employee(id));
    }
}
