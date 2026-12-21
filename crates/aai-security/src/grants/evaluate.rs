//! [`GrantPolicy::evaluate`]: the one question the tool gatekeeper asks.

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
use serde_json::json;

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
        let call = &req.call;
        if call.tool.trim().is_empty() {
            return self
                .refuse(
                    req,
                    RefusalKind::InvalidRequest,
                    "the call names no tool".into(),
                    None,
                )
                .await;
        }
        let folder = match normalize_folder(&call.working_folder) {
            Ok(f) => f,
            Err(e) => {
                return self.refuse(req, RefusalKind::InvalidRequest, e, None).await;
            }
        };
        if let Some(h) = hard_refusal(call, self.app_data_dir.as_deref()) {
            let reason = format!(
                "{} is never allowed for AI employees, with or without approval.",
                h.description
            );
            return self
                .refuse(req, RefusalKind::HardRefused, reason, Some(h.id))
                .await;
        }
        let outcome = if call.action.one_time_only() || call.risk == RiskLevel::Critical {
            Outcome::NeedsHuman {
                reason: format!(
                    "{} actions at {} risk need a person's approval every time; they can never \
                     be allowed permanently",
                    call.action.as_str(),
                    crate::audit::risk_str(call.risk)
                ),
            }
        } else {
            self.match_grants(req, &folder).await?
        };
        // Nobody has to be asked for this, so nothing is refused or recorded
        // as refused: the approval policy, which allows it, decides.
        if matches!(outcome, Outcome::NeedsHuman { .. }) && may_read_unattended(req) {
            return Ok(outcome);
        }
        match deny_when_no_approver(outcome, req.attendance, &call.summary) {
            Outcome::Refused { kind, reason } => self.refuse(req, kind, reason, None).await,
            other => Ok(other),
        }
    }

    async fn find_grant(
        &self,
        req: &GrantRequest,
        employee: EmployeeId,
        folder: &str,
        fp: &str,
    ) -> SecurityResult<Option<Grant>> {
        let call = &req.call;
        let found = store::candidates(
            self.pool(),
            call.company,
            employee,
            &call.tool,
            call.action,
            folder,
            self.now(),
            req.run,
        )
        .await?;
        Ok(found.into_iter().find(|g| covers(g, call, fp, folder)))
    }

    async fn match_grants(&self, req: &GrantRequest, folder: &str) -> SecurityResult<Outcome> {
        let call = &req.call;
        let fp = fingerprint(&call.arguments);
        let Some(grant) = self.find_grant(req, call.employee, folder, &fp).await? else {
            return Ok(Outcome::NeedsHuman {
                reason: "no standing or run permission covers this exact action".into(),
            });
        };
        // Delegated work: everyone up the chain must be allowed this too.
        for &asker in req.delegated_by.iter().filter(|&&d| d != call.employee) {
            if self.find_grant(req, asker, folder, &fp).await?.is_none() {
                return Ok(Outcome::NeedsHuman {
                    reason: format!(
                        "this work was delegated by employee {asker}, who has no permission for \
                         this action; delegated work never gets more autonomy than whoever asked"
                    ),
                });
            }
        }
        // Counting the use is conditional on the grant still being active, so
        // a revoke or expiry that raced this check wins.
        if !store::note_use(self.pool(), grant.id, self.now()).await? {
            return Ok(Outcome::NeedsHuman {
                reason: "the permission that covered this was revoked or expired just now".into(),
            });
        }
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
        Ok(Outcome::Allowed { grant_id: grant.id })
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
