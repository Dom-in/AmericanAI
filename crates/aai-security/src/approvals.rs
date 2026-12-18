//! Human decisions on held actions, and grants of permissions to AI employees.
//!
//! The stores that hold actions waiting for a human live in domain crates
//! (`aai_tools::ApprovalStore` for tool calls, `aai_org` recruitment
//! proposals). They take *who decided* as a plain value (`decided_by: &str`,
//! `Approver::Owner`) because they cannot depend on this crate. This module is
//! the check that must run first:
//!
//! 1. [`SecurityService::decide_approval`] takes the [`Actor`] of the command,
//!    never a name. A non-human actor (an AI employee, the system, a device)
//!    is refused, so an agent can neither approve its own held action nor
//!    another agent's. A human needs the role the permission matrix and the
//!    security policy require for the risk, and, for
//!    [`ApproverRequirement::Owner`], the owner role.
//! 2. The decision is written to the audit trail (actor, target, before and
//!    after status) *before* it is returned.
//! 3. Only then does the caller apply it to the domain store, using
//!    [`ApprovalDecision::decided_by`] as the `decided_by` value and passing
//!    `Approver::Owner` only when [`ApprovalDecision::by_owner`] is true.
//!
//! An [`ApprovalDecision`] has no public constructor and cannot be
//! deserialised: holding one proves that this check passed.
//!
//! [`SecurityService::authorize_permission_grant`] does the same for widening
//! an AI employee's tool permissions or decision authority.

use crate::actor::{Actor, ActorKind, ActorRef};
use crate::audit::{AuditEntry, AuditOutcome, AuditRecord};
use crate::authz::{Action, Resource};
use crate::error::{SecurityError, SecurityResult};
use crate::ids::{SessionId, UserId};
use crate::roles::Role;
use crate::service::SecurityService;
use aai_core::RiskLevel;
use aai_core::id::{CompanyId, EmployeeId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// What the human decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Approve,
    Deny,
}

impl Verdict {
    /// Status of the held action after this verdict.
    pub fn status_after(self) -> &'static str {
        match self {
            Verdict::Approve => "approved",
            Verdict::Deny => "rejected",
        }
    }
}

/// Who may approve a held action, on top of the role needed for its risk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApproverRequirement {
    /// Whoever the permission matrix and the security policy allow for the
    /// risk level (`approval.approve_<risk>`).
    ByRisk,
    /// Only a human with the owner role. Use for `aai_org`
    /// `ApprovalRequirement::Owner` (permission escalations, `always_ask`
    /// companies) and for anything the caller would otherwise mark
    /// `Approver::Owner`.
    Owner,
}

/// The held action a human is deciding on, as described by the domain store
/// that holds it. Describes the *target*; it carries no authority.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HeldAction {
    /// What kind of thing is held, e.g. `tool_call` or `recruitment`.
    pub kind: String,
    /// Its id in the domain store (e.g. the `ApprovalId`).
    pub id: String,
    pub company: Option<CompanyId>,
    pub risk: RiskLevel,
    pub requires: ApproverRequirement,
    /// The AI employee whose action is held, if any.
    pub requested_by: Option<EmployeeId>,
    /// Short description shown to the user; redacted before it is audited.
    pub summary: String,
}

/// Proof that a human with sufficient authority decided on a held action and
/// that the decision is in the audit trail. Not constructible outside this
/// crate, not deserialisable, not `Clone`.
#[derive(Debug, PartialEq, Serialize)]
pub struct ApprovalDecision {
    verdict: Verdict,
    held_kind: String,
    held_id: String,
    user_id: UserId,
    session_id: SessionId,
    role: Role,
    decided_at: DateTime<Utc>,
    audit_seq: i64,
}

impl ApprovalDecision {
    pub fn verdict(&self) -> Verdict {
        self.verdict
    }
    pub fn held_kind(&self) -> &str {
        &self.held_kind
    }
    pub fn held_id(&self) -> &str {
        &self.held_id
    }
    pub fn user_id(&self) -> UserId {
        self.user_id
    }
    pub fn role(&self) -> Role {
        self.role
    }
    pub fn decided_at(&self) -> DateTime<Utc> {
        self.decided_at
    }
    /// Sequence number of the audit row that records this decision.
    pub fn audit_seq(&self) -> i64 {
        self.audit_seq
    }
    /// The value to store as `decided_by` in a domain store
    /// (`aai_tools::ApprovalStore::approve` / `reject`): `user:<uuid>`.
    pub fn decided_by(&self) -> String {
        format!("user:{}", self.user_id)
    }
    /// True only when an owner decided. The sole case in which a caller may
    /// pass `aai_org::Approver::Owner`.
    pub fn by_owner(&self) -> bool {
        self.role == Role::Owner
    }
}

/// A requested widening of an AI employee's permissions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PermissionGrant {
    pub company: CompanyId,
    pub employee: EmployeeId,
    /// The employee's permissions before the change (e.g. allowed tools,
    /// decision authority), as the owning crate represents them.
    pub before: Value,
    /// The permissions after the change.
    pub after: Value,
    pub reason: String,
}

fn held_resource(held: &HeldAction) -> Resource {
    Resource::Approval {
        company: held.company,
        id: Some(held.id.clone()),
    }
}

fn held_details(held: &HeldAction, verdict: Verdict, note: Option<&str>) -> Value {
    json!({
        "held_kind": held.kind,
        "held_id": held.id,
        "verdict": verdict,
        "risk": held.risk,
        "requires": held.requires,
        "requested_by": held.requested_by,
        "summary": held.summary,
        "note": note,
        "before": { "status": "pending" },
        "after": { "status": verdict.status_after() },
    })
}

impl SecurityService {
    /// Decide on a held action. See the module documentation.
    ///
    /// * `Approve` needs `approval.approve_<risk>` (matrix + policy floor,
    ///   re-authentication where the policy asks for it), and the owner role
    ///   when `held.requires` is [`ApproverRequirement::Owner`].
    /// * `Deny` needs `approval.reject`. Refusing is the safe direction, so
    ///   an owner-only action may be rejected by anyone allowed to reject.
    /// * Non-human actors are always refused.
    ///
    /// Every refusal and every decision is audited. On success the caller
    /// applies the decision to the domain store; if that fails (for example
    /// the action was already decided), call
    /// [`SecurityService::record_approval_not_applied`].
    pub async fn decide_approval(
        &self,
        actor: &Actor,
        held: &HeldAction,
        verdict: Verdict,
        note: Option<&str>,
    ) -> SecurityResult<ApprovalDecision> {
        if held.kind.trim().is_empty() || held.id.trim().is_empty() {
            return Err(SecurityError::Invalid(
                "a held action needs a kind and an id".into(),
            ));
        }
        let action = match verdict {
            Verdict::Approve => Action::approve(held.risk),
            Verdict::Deny => Action::ApprovalReject,
        };
        let resource = held_resource(held);
        let details = held_details(held, verdict, note);
        // The non-human path of the matrix refuses agents, but say plainly why
        // and keep the requested verdict in the trail.
        let Actor::Human(human) = actor else {
            let reason = format!(
                "only a signed-in human can decide on held actions; {} cannot",
                actor.kind().as_str()
            );
            self.inner
                .audit
                .record(
                    AuditEntry::new(actor, action, &resource, AuditOutcome::Denied)
                        .with_reason(reason.clone())
                        .with_details(details),
                )
                .await?;
            return Err(SecurityError::Denied(reason));
        };
        self.require(actor, action, &resource).await?;
        if verdict == Verdict::Approve
            && held.requires == ApproverRequirement::Owner
            && human.role() != Role::Owner
        {
            self.inner
                .audit
                .record(
                    AuditEntry::new(actor, action, &resource, AuditOutcome::Denied)
                        .with_reason(format!(
                            "only an owner may approve this; a {} may not",
                            human.role()
                        ))
                        .with_details(details),
                )
                .await?;
            return Err(SecurityError::RequiresApproval {
                by: Role::Owner,
                action: action.as_str().to_string(),
            });
        }
        let mut entry =
            AuditEntry::new(actor, action, &resource, AuditOutcome::Allowed).with_details(details);
        if let Some(n) = note {
            entry = entry.with_reason(n);
        }
        let record = self.inner.audit.record(entry).await?;
        Ok(ApprovalDecision {
            verdict,
            held_kind: held.kind.clone(),
            held_id: held.id.clone(),
            user_id: human.user_id(),
            session_id: human.session_id(),
            role: human.role(),
            decided_at: record.at,
            audit_seq: record.seq,
        })
    }

    /// Record that an audited decision could not be applied to the domain
    /// store (already decided by someone else, store error, ...). Consumes
    /// the decision so it cannot be applied afterwards.
    pub async fn record_approval_not_applied(
        &self,
        decision: ApprovalDecision,
        reason: &str,
    ) -> SecurityResult<AuditRecord> {
        let actor = ActorRef::from_stored(
            ActorKind::Human,
            Some(decision.user_id.to_string()),
            Some(decision.session_id.to_string()),
        );
        self.inner
            .audit
            .record(
                AuditEntry::custom(actor, "approval.apply", "approval", AuditOutcome::Failed)
                    .with_resource_id(decision.held_id.clone())
                    .with_reason(reason)
                    .with_details(json!({
                        "held_kind": decision.held_kind,
                        "verdict": decision.verdict,
                        "decision_audit_seq": decision.audit_seq,
                    })),
            )
            .await
    }

    /// Authorise and audit widening an AI employee's permissions
    /// (`employee.grant_permissions`). Returns the audit row; the caller then
    /// applies the change in the owning crate.
    ///
    /// Only humans can grant (owners and admins; a manager needs an admin):
    /// an AI employee can never widen its own permissions or another
    /// employee's. The audit row holds the actor, the employee and the
    /// permissions before and after.
    pub async fn authorize_permission_grant(
        &self,
        actor: &Actor,
        grant: &PermissionGrant,
    ) -> SecurityResult<AuditRecord> {
        let resource = Resource::Employee {
            company: grant.company,
            employee: Some(grant.employee),
        };
        let details = json!({
            "change": "permissions",
            "before": grant.before,
            "after": grant.after,
        });
        if let Actor::Employee(_) = actor {
            let reason = if *actor == Actor::Employee(grant.employee) {
                "an AI employee cannot grant permissions to itself"
            } else {
                "an AI employee cannot grant permissions"
            };
            self.inner
                .audit
                .record(
                    AuditEntry::new(
                        actor,
                        Action::EmployeeGrantPermissions,
                        &resource,
                        AuditOutcome::Denied,
                    )
                    .with_reason(reason)
                    .with_details(details),
                )
                .await?;
            return Err(SecurityError::Denied(reason.into()));
        }
        self.require(actor, Action::EmployeeGrantPermissions, &resource)
            .await?;
        if grant.before == grant.after {
            return Err(SecurityError::Invalid(
                "the grant does not change any permission".into(),
            ));
        }
        self.inner
            .audit
            .record(
                AuditEntry::new(
                    actor,
                    Action::EmployeeGrantPermissions,
                    &resource,
                    AuditOutcome::Allowed,
                )
                .with_reason(grant.reason.clone())
                .with_details(details),
            )
            .await
    }
}
