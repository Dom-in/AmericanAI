//! Creating grants.
//!
//! Order for every change: check, authorise, audit, then act. If the act
//! fails after the audit row was written, a `failed` row follows it.

use super::GrantPolicy;
use super::hard_refused::hard_refusal;
use super::scope::{fingerprint, normalize_folder};
use super::store::{self, NewRow};
use super::types::{
    ArgScope, CallScope, DAY_GRANT_HOURS, DEFAULT_EXPIRY_DAYS, Grant, GrantId, GrantKind,
    MAX_EXPIRY_DAYS, RUN_GRANT_MAX_HOURS,
};
use crate::actor::Actor;
use crate::audit::{AuditEntry, AuditOutcome, risk_str};
use crate::authz::{Action, Resource};
use crate::clock::add_secs;
use crate::error::{SecurityError, SecurityResult};
use aai_core::RiskLevel;
use aai_core::id::{CompanyId, RunId};
use serde_json::{Value, json};

const DAY_SECS: u64 = 24 * 60 * 60;

/// How long the person chose to allow a call for.
#[derive(Clone, Copy)]
enum Lasts {
    /// "Always allow", for so many days.
    Days(Option<u32>),
    Run(RunId),
    Day,
}

impl GrantPolicy {
    /// "Always allow": a standing grant for this call's scope. Only a person
    /// with the right to approve the call's risk *and* to grant permissions
    /// (`employee.grant_permissions`) may create one. `expires_in_days`
    /// defaults to 30 and may not exceed 90.
    pub async fn create_standing(
        &self,
        actor: &Actor,
        call: &CallScope,
        arg_scope: ArgScope,
        expires_in_days: Option<u32>,
        reason: &str,
    ) -> SecurityResult<Grant> {
        self.create(actor, call, arg_scope, Lasts::Days(expires_in_days), reason)
            .await
    }

    /// "Allow for this run": a grant that ends when `run` ends (and after
    /// 24 hours at the latest). Needs the right to approve the call's risk.
    pub async fn allow_for_run(
        &self,
        actor: &Actor,
        call: &CallScope,
        run: RunId,
        arg_scope: ArgScope,
        reason: &str,
    ) -> SecurityResult<Grant> {
        self.create(actor, call, arg_scope, Lasts::Run(run), reason)
            .await
    }

    /// "Allow for 24 hours": covers the call in any run of the employee and
    /// ends [`DAY_GRANT_HOURS`] from now, or at once when the computer's clock
    /// is set back. It outlasts the run, so it needs the same rights as
    /// [`Self::create_standing`], and a company that forbids standing grants
    /// forbids it too. It cannot be extended; a person makes a new one.
    pub async fn allow_for_day(
        &self,
        actor: &Actor,
        call: &CallScope,
        arg_scope: ArgScope,
        reason: &str,
    ) -> SecurityResult<Grant> {
        self.create(actor, call, arg_scope, Lasts::Day, reason)
            .await
    }

    async fn create(
        &self,
        actor: &Actor,
        call: &CallScope,
        arg_scope: ArgScope,
        lasts: Lasts,
        reason: &str,
    ) -> SecurityResult<Grant> {
        let (kind, run, expires_in_days) = match lasts {
            Lasts::Days(days) => (GrantKind::Standing, None, days),
            Lasts::Run(run) => (GrantKind::Run, Some(run), None),
            Lasts::Day => (GrantKind::Day, None, None),
        };
        let fp = fingerprint(&call.arguments);
        let mut details = json!({
            "grant_kind": kind.as_str(),
            "employee": call.employee,
            "run": run,
            "tool": call.tool,
            "action_kind": call.action.as_str(),
            "risk": risk_str(call.risk),
            "arg_scope": arg_scope,
            "args_fingerprint": fp,
            "working_folder": call.working_folder,
            "expires_in_days": expires_in_days,
            "summary": call.summary,
        });
        let denied = |m: String| (m.clone(), SecurityError::Denied(m));
        let invalid = |m: String| (m.clone(), SecurityError::Invalid(m));

        let Actor::Human(human) = actor else {
            let (m, e) = denied(format!(
                "only a signed-in person can create a permission; {} cannot",
                actor.kind().as_str()
            ));
            return self.refuse_create(actor, call, details, m, e).await;
        };
        let checked: Result<(String, Option<String>), (String, SecurityError)> = (|| {
            if let Some(h) = hard_refusal(call, self.app_data_dir.as_deref()) {
                return Err(denied(format!("{} can never be allowed", h.description)));
            }
            if call.action.one_time_only() || call.risk == RiskLevel::Critical {
                return Err(denied(format!(
                    "{} actions at {} risk can only be approved one at a time",
                    call.action.as_str(),
                    risk_str(call.risk)
                )));
            }
            if call.tool.trim().is_empty() {
                return Err(invalid("the call names no tool".into()));
            }
            let folder = normalize_folder(&call.working_folder).map_err(invalid)?;
            let pattern = match &arg_scope {
                ArgScope::Exact => None,
                ArgScope::ReadPattern { pattern } => {
                    if !call.action.is_read_only() || call.risk != RiskLevel::Low {
                        return Err(invalid(
                            "an argument pattern is only allowed for read-only, low-risk calls"
                                .into(),
                        ));
                    }
                    let p = pattern.validated(&folder).map_err(invalid)?;
                    if !p.matches(&call.arguments, &folder) {
                        return Err(invalid(
                            "the argument pattern does not match the call it was made from".into(),
                        ));
                    }
                    Some(serde_json::to_string(&p).map_err(|e| invalid(e.to_string()))?)
                }
            };
            if let Some(d) = expires_in_days
                && !(1..=MAX_EXPIRY_DAYS).contains(&d)
            {
                return Err(invalid(format!(
                    "a permission lasts between 1 and {MAX_EXPIRY_DAYS} days"
                )));
            }
            Ok((folder, pattern))
        })();
        let (folder, pattern_json) = match checked {
            Ok(v) => v,
            Err((m, e)) => return self.refuse_create(actor, call, details, m, e).await,
        };
        if kind != GrantKind::Run && store::forbids_standing(self.pool(), call.company).await? {
            let (m, e) = denied("this company does not allow permanent permissions".into());
            return self.refuse_create(actor, call, details, m, e).await;
        }
        if let Some(r) = run
            && store::run_ended(self.pool(), r).await?
        {
            let (m, e) = denied("that run has already ended".into());
            return self.refuse_create(actor, call, details, m, e).await;
        }
        let approval = Resource::Approval {
            company: Some(call.company),
            id: None,
        };
        self.svc
            .require(actor, Action::approve(call.risk), &approval)
            .await?;
        if kind != GrantKind::Run {
            let employee = Resource::Employee {
                company: call.company,
                employee: Some(call.employee),
            };
            self.svc
                .require(actor, Action::EmployeeGrantPermissions, &employee)
                .await?;
        }

        let now = self.time().await?;
        let expires_at = match kind {
            GrantKind::Standing => add_secs(
                now,
                u64::from(expires_in_days.unwrap_or(DEFAULT_EXPIRY_DAYS)) * DAY_SECS,
            ),
            GrantKind::Run => add_secs(now, RUN_GRANT_MAX_HOURS * 60 * 60),
            GrantKind::Day => add_secs(now, u64::from(DAY_GRANT_HOURS) * 60 * 60),
        };
        details["expires_at"] = json!(expires_at);
        let id = GrantId::new();
        let record = self
            .svc
            .inner
            .audit
            .record(
                AuditEntry::custom(actor, "grant.create", "grant", AuditOutcome::Allowed)
                    .with_resource_id(id.to_string())
                    .with_company(call.company)
                    .with_risk(call.risk)
                    .with_reason(reason)
                    .with_details(details),
            )
            .await?;
        let grant = Grant {
            id,
            kind,
            company: call.company,
            employee: call.employee,
            run,
            tool: call.tool.clone(),
            action: call.action,
            max_risk: call.risk,
            arg_fingerprint: matches!(arg_scope, ArgScope::Exact).then(|| fp.clone()),
            arg_scope,
            working_folder: folder,
            summary: call.summary.clone(),
            created_by: format!("user:{}", human.user_id()),
            created_at: now,
            expires_at,
            create_audit_seq: record.seq,
            revoked_at: None,
            revoked_by: None,
            revoke_reason: None,
            use_count: 0,
            last_used_at: None,
        };
        let row = NewRow {
            grant: &grant,
            session: human.session_id().to_string(),
            pattern_json,
        };
        if let Err(e) = self.insert_rechecked(row).await {
            self.record_failed(actor, "grant.create", id, call.company, &e.to_string())
                .await?;
            return Err(e);
        }
        Ok(grant)
    }

    /// Insert in one `BEGIN IMMEDIATE` transaction, re-checking the company
    /// switch and the run's end inside it so a concurrent change wins.
    async fn insert_rechecked(&self, row: NewRow<'_>) -> SecurityResult<()> {
        let g = row.grant;
        let mut tx = self.pool().begin_with("BEGIN IMMEDIATE").await?;
        if g.kind != GrantKind::Run && store::forbids_standing(&mut *tx, g.company).await? {
            return Err(SecurityError::Denied(
                "this company does not allow permanent permissions".into(),
            ));
        }
        if let Some(r) = g.run
            && store::run_ended(&mut *tx, r).await?
        {
            return Err(SecurityError::Denied("that run has already ended".into()));
        }
        store::insert(&mut *tx, row).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn refuse_create(
        &self,
        actor: &Actor,
        call: &CallScope,
        details: Value,
        reason: String,
        err: SecurityError,
    ) -> SecurityResult<Grant> {
        self.svc
            .inner
            .audit
            .record(
                AuditEntry::custom(actor, "grant.create", "grant", AuditOutcome::Denied)
                    .with_company(call.company)
                    .with_risk(call.risk)
                    .with_reason(reason)
                    .with_details(details),
            )
            .await?;
        Err(err)
    }

    pub(super) async fn record_failed(
        &self,
        actor: &Actor,
        action: &str,
        id: GrantId,
        company: CompanyId,
        reason: &str,
    ) -> SecurityResult<()> {
        self.svc
            .inner
            .audit
            .record(
                AuditEntry::custom(actor, action, "grant", AuditOutcome::Failed)
                    .with_resource_id(id.to_string())
                    .with_company(company)
                    .with_reason(reason),
            )
            .await?;
        Ok(())
    }
}
