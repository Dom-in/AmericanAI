//! Revoking and listing grants, the company switch, and ending runs.

use super::store;
use super::types::{Grant, GrantId};
use super::{GrantPolicy, actor_label};
use crate::actor::Actor;
use crate::audit::{AuditEntry, AuditOutcome};
use crate::authz::{Action, Resource};
use crate::error::{SecurityError, SecurityResult};
use aai_core::id::{CompanyId, EmployeeId, RunId};
use serde_json::json;

impl GrantPolicy {
    /// One grant.
    pub async fn get(&self, id: GrantId) -> SecurityResult<Grant> {
        store::get(self.pool(), id)
            .await?
            .ok_or_else(|| SecurityError::not_found("grant", id))
    }

    /// Revoke a grant. A person needs `approval.reject` for its company;
    /// the system may revoke (housekeeping, e.g. a retired employee). AI
    /// employees and devices may not.
    pub async fn revoke(&self, actor: &Actor, id: GrantId, reason: &str) -> SecurityResult<Grant> {
        let grant = self.get(id).await?;
        let resource = Resource::Approval {
            company: Some(grant.company),
            id: Some(id.to_string()),
        };
        match actor {
            Actor::Human(_) => {
                self.svc
                    .require(actor, Action::ApprovalReject, &resource)
                    .await?
            }
            Actor::System => {}
            Actor::Employee(_) | Actor::Device(_) => {
                let m = format!("{} cannot revoke permissions", actor.kind().as_str());
                self.svc
                    .inner
                    .audit
                    .record(
                        AuditEntry::custom(actor, "grant.revoke", "grant", AuditOutcome::Denied)
                            .with_resource_id(id.to_string())
                            .with_company(grant.company)
                            .with_reason(m.clone()),
                    )
                    .await?;
                return Err(SecurityError::Denied(m));
            }
        }
        self.svc
            .inner
            .audit
            .record(
                AuditEntry::custom(actor, "grant.revoke", "grant", AuditOutcome::Allowed)
                    .with_resource_id(id.to_string())
                    .with_company(grant.company)
                    .with_reason(reason)
                    .with_details(json!({ "employee": grant.employee, "tool": grant.tool })),
            )
            .await?;
        let by = actor_label(actor);
        if !store::revoke(self.pool(), id, &by, reason, self.now()).await? {
            self.record_failed(actor, "grant.revoke", id, grant.company, "already revoked")
                .await?;
            return Err(SecurityError::Conflict(
                "the permission was already revoked".into(),
            ));
        }
        self.get(id).await
    }

    /// Grants of a company (optionally one employee), newest first. Needs
    /// `approval.view` for the company. Inactive (revoked or expired) ones
    /// are included only when asked.
    pub async fn list(
        &self,
        actor: &Actor,
        company: CompanyId,
        employee: Option<EmployeeId>,
        include_inactive: bool,
    ) -> SecurityResult<Vec<Grant>> {
        let resource = Resource::Approval {
            company: Some(company),
            id: None,
        };
        self.svc
            .require(actor, Action::ApprovalView, &resource)
            .await?;
        let now = self.time().await?;
        let all = store::list(self.pool(), company, employee).await?;
        Ok(all
            .into_iter()
            .filter(|g| include_inactive || g.is_active(now))
            .collect())
    }

    /// Whether the company forbids standing grants.
    pub async fn forbids_standing(&self, company: CompanyId) -> SecurityResult<bool> {
        store::forbids_standing(self.pool(), company).await
    }

    /// Turn the company switch on (forbid standing grants: needs
    /// `company.update`; existing standing grants are revoked) or off (allow
    /// them again: also needs `employee.grant_permissions`). Humans only.
    /// Returns the grants revoked.
    pub async fn set_forbid_standing(
        &self,
        actor: &Actor,
        company: CompanyId,
        forbid: bool,
        reason: &str,
    ) -> SecurityResult<Vec<GrantId>> {
        if !actor.is_human() {
            let m = format!(
                "only a person can change this; {} cannot",
                actor.kind().as_str()
            );
            self.svc
                .inner
                .audit
                .record(
                    AuditEntry::custom(
                        actor,
                        "grant.company_setting",
                        "company",
                        AuditOutcome::Denied,
                    )
                    .with_resource_id(company.to_string())
                    .with_company(company)
                    .with_reason(m.clone()),
                )
                .await?;
            return Err(SecurityError::Denied(m));
        }
        self.svc
            .require(actor, Action::CompanyUpdate, &Resource::Company(company))
            .await?;
        if !forbid {
            let any_employee = Resource::Employee {
                company,
                employee: None,
            };
            self.svc
                .require(actor, Action::EmployeeGrantPermissions, &any_employee)
                .await?;
        }
        let before = store::forbids_standing(self.pool(), company).await?;
        self.svc
            .inner
            .audit
            .record(
                AuditEntry::custom(
                    actor,
                    "grant.company_setting",
                    "company",
                    AuditOutcome::Allowed,
                )
                .with_resource_id(company.to_string())
                .with_company(company)
                .with_reason(reason)
                .with_details(json!({
                    "before": { "forbid_standing": before },
                    "after": { "forbid_standing": forbid },
                })),
            )
            .await?;
        let by = actor_label(actor);
        let now = self.now();
        let applied: SecurityResult<Vec<GrantId>> = async {
            let mut tx = self.pool().begin_with("BEGIN IMMEDIATE").await?;
            store::set_forbids(&mut *tx, company, forbid, &by, now).await?;
            let mut revoked = Vec::new();
            if forbid {
                for id in store::active_standing_ids(&mut *tx, company, now).await? {
                    if store::revoke(
                        &mut *tx,
                        id,
                        &by,
                        "company forbids permanent permissions",
                        now,
                    )
                    .await?
                    {
                        revoked.push(id);
                    }
                }
            }
            tx.commit().await?;
            Ok(revoked)
        }
        .await;
        let revoked = match applied {
            Ok(r) => r,
            Err(e) => {
                self.svc
                    .inner
                    .audit
                    .record(
                        AuditEntry::custom(
                            actor,
                            "grant.company_setting",
                            "company",
                            AuditOutcome::Failed,
                        )
                        .with_resource_id(company.to_string())
                        .with_company(company)
                        .with_reason(e.to_string()),
                    )
                    .await?;
                return Err(e);
            }
        };
        for id in &revoked {
            self.svc
                .inner
                .audit
                .record(
                    AuditEntry::custom(actor, "grant.revoke", "grant", AuditOutcome::Allowed)
                        .with_resource_id(id.to_string())
                        .with_company(company)
                        .with_reason("company forbids permanent permissions"),
                )
                .await?;
        }
        Ok(revoked)
    }

    /// The run has ended: its run grants stop and no new ones can be made
    /// for it. Anyone may report this (it only narrows); normally the
    /// runtime as [`Actor::System`]. Ending the run is done before the audit
    /// row is written, because narrowing must not wait on the audit trail; an
    /// audit failure is still returned as an error. Returns the grants ended.
    pub async fn end_run(&self, actor: &Actor, run: RunId) -> SecurityResult<Vec<GrantId>> {
        let by = actor_label(actor);
        let now = self.now();
        let mut tx = self.pool().begin_with("BEGIN IMMEDIATE").await?;
        store::mark_run_ended(&mut *tx, run, now).await?;
        let mut ended = Vec::new();
        for id in store::active_run_ids(&mut *tx, run).await? {
            if store::revoke(&mut *tx, id, &by, "run ended", now).await? {
                ended.push(id);
            }
        }
        tx.commit().await?;
        self.svc
            .inner
            .audit
            .record(
                AuditEntry::custom(actor, "grant.run_ended", "run", AuditOutcome::Allowed)
                    .with_resource_id(run.to_string())
                    .with_run(run)
                    .with_details(json!({ "revoked": ended })),
            )
            .await?;
        Ok(ended)
    }
}
