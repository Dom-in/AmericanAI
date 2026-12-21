//! [`GrantPolicy::evaluate`]: the one question the tool gatekeeper asks, and
//! [`GrantPolicy::look`]: the same answer for a screen, without using it.
//!
//! Both take the answer from `decide`. `evaluate` then records it.

use super::GrantPolicy;
use super::hard_refused::hard_refusal;
use super::inherit::{deny_when_no_approver, may_read_unattended};
use super::scope::{fingerprint, normalize_folder};
use super::store;
use super::types::{ArgScope, CallScope, Grant, GrantRequest, Outcome, RefusalKind};
use crate::actor::ActorRef;
use crate::audit::{AuditEntry, AuditOutcome};
use crate::error::SecurityResult;
use aai_core::RiskLevel;
use aai_core::id::EmployeeId;
use chrono::{DateTime, Utc};
use serde_json::json;

/// What [`GrantPolicy::decide`] found. Nothing is recorded yet.
enum Decided {
    Covered {
        grant: Box<Grant>,
        fingerprint: String,
        folder: String,
        now: DateTime<Utc>,
    },
    NeedsHuman {
        reason: String,
    },
    Refused {
        kind: RefusalKind,
        reason: String,
        /// The entry of the hard-refused list, if that is why.
        hard: Option<&'static str>,
    },
}

/// Hold for a person, or refuse when nobody can answer. The few reads allowed
/// without anybody to ask are left to the approval policy, which allows them,
/// so nothing is refused or recorded as refused.
fn ask_a_person(req: &GrantRequest, reason: String) -> Decided {
    if may_read_unattended(req) {
        return Decided::NeedsHuman { reason };
    }
    let held = Outcome::NeedsHuman { reason };
    match deny_when_no_approver(held, req.attendance, &req.call.summary) {
        Outcome::Refused { kind, reason } => Decided::Refused {
            kind,
            reason,
            hard: None,
        },
        Outcome::NeedsHuman { reason } => Decided::NeedsHuman { reason },
        // It returns what it was given or a refusal.
        Outcome::Allowed { .. } => Decided::NeedsHuman {
            reason: String::new(),
        },
    }
}

/// Whether `g` covers `call` (already known to match company, employee, tool,
/// action and folder): the risk is within the grant and the arguments match.
fn covers(g: &Grant, call: &CallScope, fp: &str, folder: &str) -> bool {
    if call.risk > g.max_risk || call.action != g.action {
        return false;
    }
    match &g.arg_scope {
        ArgScope::Exact => g.arg_fingerprint.as_deref() == Some(fp),
        ArgScope::ReadPattern { pattern } => {
            call.action.is_read_only()
                && call.risk == RiskLevel::Low
                && pattern.matches(&call.arguments, folder)
        }
    }
}

impl GrantPolicy {
    /// Decide a tool call. See the module documentation.
    ///
    /// `Err` means the decision could not be made or could not be audited
    /// (database or audit failure). The caller must treat it as "not
    /// allowed": hold the call or fail it, never run it.
    pub async fn evaluate(&self, req: &GrantRequest) -> SecurityResult<Outcome> {
        let (grant, fp, folder, now) = match self.decide(req).await? {
            Decided::Refused { kind, reason, hard } => {
                return self.refuse(req, kind, reason, hard).await;
            }
            Decided::NeedsHuman { reason } => return Ok(Outcome::NeedsHuman { reason }),
            Decided::Covered {
                grant,
                fingerprint,
                folder,
                now,
            } => (grant, fingerprint, folder, now),
        };
        // Counting the use is conditional on the grant still being active, so
        // a revoke or expiry that raced this check wins.
        if !store::note_use(self.pool(), grant.id, now).await? {
            let reason = "the permission that covered this was revoked or expired just now";
            return match ask_a_person(req, reason.into()) {
                Decided::Refused { kind, reason, hard } => {
                    self.refuse(req, kind, reason, hard).await
                }
                _ => Ok(Outcome::NeedsHuman {
                    reason: reason.into(),
                }),
            };
        }
        self.record_use(req, &grant, &fp, &folder).await?;
        Ok(Outcome::Allowed { grant_id: grant.id })
    }

    /// The answer [`Self::evaluate`] would give now, for showing it to a
    /// person. It allows nothing: no use is counted and nothing is audited.
    pub async fn look(&self, req: &GrantRequest) -> SecurityResult<Outcome> {
        Ok(match self.decide(req).await? {
            Decided::Covered { grant, .. } => Outcome::Allowed { grant_id: grant.id },
            Decided::NeedsHuman { reason } => Outcome::NeedsHuman { reason },
            Decided::Refused { kind, reason, .. } => Outcome::Refused { kind, reason },
        })
    }

    async fn decide(&self, req: &GrantRequest) -> SecurityResult<Decided> {
        let call = &req.call;
        let invalid = |reason: String| Decided::Refused {
            kind: RefusalKind::InvalidRequest,
            reason,
            hard: None,
        };
        if call.tool.trim().is_empty() {
            return Ok(invalid("the call names no tool".into()));
        }
        let folder = match normalize_folder(&call.working_folder) {
            Ok(f) => f,
            Err(e) => return Ok(invalid(e)),
        };
        if let Some(h) = hard_refusal(call, self.app_data_dir.as_deref()) {
            return Ok(Decided::Refused {
                kind: RefusalKind::HardRefused,
                reason: format!(
                    "{} is never allowed for AI employees, with or without approval.",
                    h.description
                ),
                hard: Some(h.id),
            });
        }
        if call.action.one_time_only() || call.risk == RiskLevel::Critical {
            let reason = format!(
                "{} actions at {} risk need a person's approval every time; they can never \
                 be allowed permanently",
                call.action.as_str(),
                crate::audit::risk_str(call.risk)
            );
            return Ok(ask_a_person(req, reason));
        }
        let now = self.time().await?;
        let fp = fingerprint(&call.arguments);
        let Some(grant) = self
            .find_grant(req, call.employee, &folder, &fp, now)
            .await?
        else {
            let reason = "no standing or run permission covers this exact action";
            return Ok(ask_a_person(req, reason.into()));
        };
        // Delegated work: everyone up the chain must be allowed this too.
        for &asker in req.delegated_by.iter().filter(|&&d| d != call.employee) {
            if self
                .find_grant(req, asker, &folder, &fp, now)
                .await?
                .is_none()
            {
                let reason = format!(
                    "this work was delegated by employee {asker}, who has no permission for \
                     this action; delegated work never gets more autonomy than whoever asked"
                );
                return Ok(ask_a_person(req, reason));
            }
        }
        Ok(Decided::Covered {
            grant: Box::new(grant),
            fingerprint: fp,
            folder,
            now,
        })
    }

    async fn find_grant(
        &self,
        req: &GrantRequest,
        employee: EmployeeId,
        folder: &str,
        fp: &str,
        now: DateTime<Utc>,
    ) -> SecurityResult<Option<Grant>> {
        let call = &req.call;
        let found = store::candidates(
            self.pool(),
            call.company,
            employee,
            &call.tool,
            call.action,
            folder,
            now,
            req.run,
        )
        .await?;
        Ok(found.into_iter().find(|g| covers(g, call, fp, folder)))
    }

    async fn record_use(
        &self,
        req: &GrantRequest,
        grant: &Grant,
        fp: &str,
        folder: &str,
    ) -> SecurityResult<()> {
        let call = &req.call;
        self.svc
            .inner
            .audit
            .record(
                AuditEntry::custom(
                    ActorRef::employee(call.employee),
                    "grant.use",
                    "grant",
                    AuditOutcome::Allowed,
                )
                .with_resource_id(grant.id.to_string())
                .with_company(call.company)
                .with_run(req.run)
                .with_risk(call.risk)
                .with_reason(call.summary.clone())
                .with_details(json!({
                    "grant_kind": grant.kind.as_str(),
                    "tool": call.tool,
                    "action_kind": call.action.as_str(),
                    "args_fingerprint": fp,
                    "working_folder": folder,
                    "delegated_by": req.delegated_by,
                    "use_count": grant.use_count + 1,
                })),
            )
            .await?;
        Ok(())
    }

    /// Audit a refusal, then return it.
    async fn refuse(
        &self,
        req: &GrantRequest,
        kind: RefusalKind,
        reason: String,
        hard_refusal_id: Option<&'static str>,
    ) -> SecurityResult<Outcome> {
        let call = &req.call;
        let action = match kind {
            RefusalKind::HardRefused => "grant.hard_refused",
            RefusalKind::NoApproverAvailable => "grant.unattended_denied",
            RefusalKind::InvalidRequest => "grant.invalid_request",
        };
        self.svc
            .inner
            .audit
            .record(
                AuditEntry::custom(
                    ActorRef::employee(call.employee),
                    action,
                    "tool_call",
                    AuditOutcome::Denied,
                )
                .with_resource_id(call.tool.clone())
                .with_company(call.company)
                .with_run(req.run)
                .with_risk(call.risk)
                .with_reason(reason.clone())
                .with_details(json!({
                    "refusal": kind,
                    "hard_refusal": hard_refusal_id,
                    "tool": call.tool,
                    "action_kind": call.action.as_str(),
                    "args_fingerprint": fingerprint(&call.arguments),
                    "working_folder": call.working_folder,
                    "summary": call.summary,
                    "delegated_by": req.delegated_by,
                    "attendance": req.attendance,
                })),
            )
            .await?;
        Ok(Outcome::Refused { kind, reason })
    }
}
