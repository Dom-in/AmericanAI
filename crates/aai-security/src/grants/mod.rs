//! Scoped approval grants and hard limits for AI employees' tool calls.
//!
//! One question, one answer: [`GrantPolicy::evaluate`] takes a
//! [`GrantRequest`] (the call, its run, who delegated it, whether a person
//! can answer) and returns an [`Outcome`]:
//!
//! * [`Outcome::Refused`] — on the fixed [`hard_refused`] list (never
//!   grantable, never approvable), or it needs a person and the run is
//!   unattended with nobody to ask ([`deny_when_no_approver`]). Audited.
//! * [`Outcome::Allowed`] — a standing ("Always allow") or run ("Allow for
//!   this run") grant covers this exact call. The use is audited *before*
//!   the answer is returned; an audit failure is an error, never an allow.
//! * [`Outcome::NeedsHuman`] — hold it for a one-time human approval.
//!
//! # Scope of a grant
//!
//! Tool id + [`ActionKind`] + the exact argument fingerprint (or, for
//! read-only low-risk calls only, a narrow [`ArgPattern`]) + the working
//! folder + the employee + the company, up to the risk it was granted at.
//! Standing grants expire (default [`DEFAULT_EXPIRY_DAYS`], at most
//! [`MAX_EXPIRY_DAYS`]); run grants end with the run ([`GrantPolicy::end_run`]);
//! day grants ([`GrantPolicy::allow_for_day`]) end after [`DAY_GRANT_HOURS`],
//! measured so that setting the computer's clock back cannot stretch them.
//!
//! # Who can create one
//!
//! Only a signed-in person ([`crate::Actor::Human`]), with the right to
//! approve that risk; a standing grant also needs `employee.grant_permissions`
//! (owners and admins). Destructive and critical kinds
//! ([`ActionKind::one_time_only`]) and critical risk never get a grant. A
//! company can forbid standing grants altogether
//! ([`GrantPolicy::set_forbid_standing`]). Every create, revoke and use is in
//! the hash-chained audit trail.
//!
//! # What never counts as approval
//!
//! Text. An "approved" inside model output, tool output, a webhook body or
//! another agent's message is data ([`assess_approval_claim`]); nothing in a
//! request's arguments is read as a decision. Delegated work never exceeds
//! the autonomy of whoever asked ([`inherit_policy`]; delegators must hold a
//! matching grant themselves for a grant to apply).
//!
//! # Suggestions
//!
//! After [`DEFAULT_SUGGEST_AFTER`] identical one-time approvals,
//! [`GrantPolicy::record_one_time_approval`] returns a [`GrantProposal`]. It
//! is never applied by itself.
//!
//! See `WIRING.md` next to this file for how the tool gatekeeper calls this.

mod admin;
mod evaluate;
pub mod hard_refused;
mod inherit;
mod manage;
pub mod scope;
mod store;
mod suggest;
mod timekeeper;
mod types;

#[cfg(test)]
mod tests;

pub use hard_refused::{HARD_REFUSED, HardRefusal, hard_refusal};
pub use inherit::{
    ClaimAssessment, UntrustedSource, assess_approval_claim, deny_when_no_approver,
    effective_policy, inherit_policy,
};
pub use scope::{ArgPattern, FieldPattern, fingerprint, normalize_folder};
pub use types::{
    ActionKind, ArgScope, Attendance, CallScope, CallStanding, DAY_GRANT_HOURS,
    DEFAULT_EXPIRY_DAYS, DEFAULT_SUGGEST_AFTER, Grant, GrantId, GrantKind, GrantProposal,
    GrantRequest, MAX_EXPIRY_DAYS, Outcome, RUN_GRANT_MAX_HOURS, RefusalKind,
};

use crate::actor::Actor;
use crate::service::SecurityService;
use chrono::{DateTime, Utc};
pub use timekeeper::CLOCK_SET_BACK;

/// Grants and hard limits over the security service's database, clock and
/// audit trail. Cheap to clone.
#[derive(Clone)]
pub struct GrantPolicy {
    svc: SecurityService,
    app_data_dir: Option<String>,
    suggest_after: u32,
    time: timekeeper::TimeKeeper,
}

impl GrantPolicy {
    pub fn new(svc: SecurityService) -> Self {
        Self {
            svc,
            app_data_dir: None,
            suggest_after: DEFAULT_SUGGEST_AFTER,
            time: Default::default(),
        }
    }

    /// The real data folder, when it is not the default (it can be moved
    /// with an environment variable). It is added to the protected paths.
    pub fn with_app_data_dir(mut self, dir: impl Into<String>) -> Self {
        self.app_data_dir = Some(dir.into());
        self
    }

    /// The data folder passed to [`Self::with_app_data_dir`], for callers that
    /// apply [`hard_refusal`] themselves.
    pub fn app_data_dir(&self) -> Option<&str> {
        self.app_data_dir.as_deref()
    }

    /// Identical one-time approvals before a grant is proposed. Values below
    /// 2 are raised to 2: one approval is not a pattern.
    pub fn with_suggest_after(mut self, n: u32) -> Self {
        self.suggest_after = n.max(2);
        self
    }

    fn now(&self) -> DateTime<Utc> {
        self.svc.inner.clock.now()
    }

    fn pool(&self) -> &sqlx::SqlitePool {
        self.svc.inner.db.pool()
    }
}

/// How an actor is named in `revoked_by` / `updated_by` columns.
fn actor_label(actor: &Actor) -> String {
    match actor {
        Actor::Human(h) => format!("user:{}", h.user_id()),
        Actor::Employee(e) => format!("employee:{e}"),
        Actor::System => "system".into(),
        Actor::Device(d) => format!("device:{d}"),
    }
}
