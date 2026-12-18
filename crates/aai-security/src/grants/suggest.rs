//! Grant suggestions from repeated one-time approvals. A suggestion is a
//! [`GrantProposal`]; nothing here creates a grant.

use super::GrantPolicy;
use super::hard_refused::hard_refusal;
use super::scope::{fingerprint, normalize_folder};
use super::store::{self, ApprovalRow};
use super::types::{
    ArgScope, CallScope, DEFAULT_EXPIRY_DAYS, GrantKind, GrantProposal, MAX_EXPIRY_DAYS,
};
use crate::actor::{ActorKind, ActorRef};
use crate::approvals::{ApprovalDecision, Verdict};
use crate::audit::{AuditEntry, AuditOutcome};
use crate::clock::add_secs;
use crate::error::{SecurityError, SecurityResult};
use aai_core::RiskLevel;
use chrono::Duration;
use serde_json::json;

impl GrantPolicy {
    /// Remember a one-time human approval of `call`, and propose a standing
    /// grant when the same call (same employee, tool, action, arguments and
    /// folder) was approved often enough.
    ///
    /// Takes the [`ApprovalDecision`] that `SecurityService::decide_approval`
    /// returned: only a real, audited human approval counts, and each one
    /// counts once. A call on the hard-refused list is refused here too, and
    /// the refusal is audited.
    pub async fn record_one_time_approval(
        &self,
        decision: &ApprovalDecision,
        call: &CallScope,
    ) -> SecurityResult<Option<GrantProposal>> {
        if decision.verdict() != Verdict::Approve {
            return Err(SecurityError::Invalid(
                "only approvals are counted towards suggestions".into(),
            ));
        }
        if let Some(h) = hard_refusal(call, self.app_data_dir.as_deref()) {
            let reason = format!("{} can never be approved", h.description);
            let actor =
                ActorRef::from_stored(ActorKind::Human, Some(decision.user_id().to_string()), None);
            self.svc
                .inner
                .audit
                .record(
                    AuditEntry::custom(
                        actor,
                        "grant.hard_refused",
                        "approval",
                        AuditOutcome::Denied,
                    )
                    .with_resource_id(decision.held_id())
                    .with_company(call.company)
                    .with_risk(call.risk)
                    .with_reason(reason.clone())
                    .with_details(json!({
                        "hard_refusal": h.id,
                        "tool": call.tool,
                        "decision_audit_seq": decision.audit_seq(),
                    })),
                )
                .await?;
            return Err(SecurityError::Denied(reason));
        }
        let folder = normalize_folder(&call.working_folder).map_err(SecurityError::Invalid)?;
        let fp = fingerprint(&call.arguments);
        let row = ApprovalRow {
            audit_seq: decision.audit_seq(),
            company: call.company,
            employee: call.employee,
            tool: &call.tool,
            action: call.action,
            fingerprint: &fp,
            folder: &folder,
            risk: call.risk,
            decided_by: decision.decided_by(),
            at: decision.decided_at(),
        };
        if let Err(e) = store::insert_approval(self.pool(), &row).await {
            if let SecurityError::Storage(aai_storage::StorageError::Sqlx(sqlx::Error::Database(
                db,
            ))) = &e
                && db.is_unique_violation()
            {
                return Err(SecurityError::Conflict(
                    "this approval was already recorded".into(),
                ));
            }
            return Err(e);
        }
        self.proposal(call, &row).await
    }

    /// The current suggestion for `call`, if there is one.
    pub async fn suggestion_for(&self, call: &CallScope) -> SecurityResult<Option<GrantProposal>> {
        let folder = normalize_folder(&call.working_folder).map_err(SecurityError::Invalid)?;
        let fp = fingerprint(&call.arguments);
        let row = ApprovalRow {
            audit_seq: 0,
            company: call.company,
            employee: call.employee,
            tool: &call.tool,
            action: call.action,
            fingerprint: &fp,
            folder: &folder,
            risk: call.risk,
            decided_by: String::new(),
            at: self.now(),
        };
        self.proposal(call, &row).await
    }

    async fn proposal(
        &self,
        call: &CallScope,
        row: &ApprovalRow<'_>,
    ) -> SecurityResult<Option<GrantProposal>> {
        let grantable = !call.action.one_time_only()
            && call.risk != RiskLevel::Critical
            && hard_refusal(call, self.app_data_dir.as_deref()).is_none();
        if !grantable || store::forbids_standing(self.pool(), call.company).await? {
            return Ok(None);
        }
        let now = self.now();
        let window = Duration::days(i64::from(MAX_EXPIRY_DAYS));
        let since = now.checked_sub_signed(window).unwrap_or(now);
        let n = store::count_same_approvals(self.pool(), row, since).await?;
        if n < i64::from(self.suggest_after) {
            return Ok(None);
        }
        // Already covered by an active standing grant: nothing to suggest.
        let existing = store::list(self.pool(), call.company, Some(call.employee)).await?;
        let covered = existing.iter().any(|g| {
            g.kind == GrantKind::Standing
                && g.is_active(now)
                && g.tool == call.tool
                && g.action == call.action
                && g.working_folder == row.folder
                && g.arg_fingerprint.as_deref() == Some(row.fingerprint)
                && call.risk <= g.max_risk
        });
        if covered {
            return Ok(None);
        }
        let until = add_secs(now, u64::from(DEFAULT_EXPIRY_DAYS) * 24 * 60 * 60);
        Ok(Some(GrantProposal {
            call: call.clone(),
            arg_scope: ArgScope::Exact,
            expires_in_days: DEFAULT_EXPIRY_DAYS,
            approvals_seen: u32::try_from(n).unwrap_or(u32::MAX),
            explanation: format!(
                "You approved \"{}\" with exactly these arguments {n} times. Allow it \
                 automatically for this employee, in this folder only, until {}? You can revoke \
                 it at any time.",
                call.summary,
                until.format("%Y-%m-%d")
            ),
        }))
    }
}
