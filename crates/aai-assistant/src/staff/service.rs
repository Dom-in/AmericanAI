//! [`Assistant`] methods for chief-of-staff proposals: draft, list, accept,
//! reject, record the outcome, expire.

use super::store::{Decided, DraftLimits, DraftRefusal};
use super::validate::validate;
use super::*;
use crate::service::Assistant;
use aai_core::{CoreError, CoreResult};
use aai_security::{Actor, Role};
use chrono::Duration as TimeDelta;

/// The user id of a human allowed to decide proposals for `company`:
/// a verified session, a role that runs companies, the company in scope.
fn decider(actor: &Actor, company: CompanyId) -> CoreResult<String> {
    let Some(human) = actor.human() else {
        return Err(CoreError::PermissionDenied(
            "only a person signed in to the app can decide a proposal".into(),
        ));
    };
    if !matches!(human.role(), Role::Owner | Role::Admin | Role::Manager) {
        return Err(CoreError::PermissionDenied(format!(
            "a {} cannot decide proposals",
            human.role().as_str()
        )));
    }
    if !human.scope().contains(company) {
        return Err(CoreError::PermissionDenied(
            "this company is outside your access".into(),
        ));
    }
    Ok(human.user_id().to_string())
}

fn clean_note(note: Option<&str>) -> Option<String> {
    note.map(str::trim)
        .filter(|n| !n.is_empty())
        .map(|n| crate::action::clip(n, 1_000))
}

impl Assistant {
    /// Draft a proposal for the owner. It is validated against the records
    /// and stored as `pending`; nothing is changed.
    ///
    /// Errors: `Invalid` for a draft that does not hold up (unknown target,
    /// empty or over-long text, not a raise, owner-only controls),
    /// `Conflict` when the company has too many pending proposals, drafted
    /// too many today, or the same change is already pending.
    pub async fn draft_staff_proposal(&self, draft: StaffDraft) -> CoreResult<StaffProposal> {
        let valid = validate(self, &draft).await?;
        let limits = &self.inner.staff_limits;
        let now = self.now();
        let ttl = TimeDelta::from_std(limits.ttl)
            .map_err(|e| CoreError::Invalid(format!("proposal lifetime: {e}")))?;
        let p = StaffProposal {
            id: StaffProposalId::new(),
            company_id: valid.action.company_id(),
            kind: valid.action.kind(),
            summary: valid.summary,
            action: valid.action,
            reason: valid.reason,
            reason_source: draft.reason_source,
            drafted_by: draft.drafted_by,
            status: StaffProposalStatus::Pending,
            created_at: now,
            expires_at: now + ttl,
            decided_at: None,
            decided_by_user: None,
            decision_note: None,
            applied_at: None,
            apply_result: None,
            apply_note: None,
        };
        let suggestion = p.kind == StaffProposalKind::AddTask;
        let (max_pending, max_today) = if suggestion {
            (
                limits.max_waiting_suggestions_per_company,
                limits.max_suggestions_per_company_per_day,
            )
        } else {
            (
                limits.max_pending_per_company,
                limits.max_drafts_per_company_per_day,
            )
        };
        let draft_limits = DraftLimits {
            suggestion,
            max_pending: i64::from(max_pending),
            max_today: i64::from(max_today),
            day_ago: now - TimeDelta::days(1),
        };
        match self
            .inner
            .staff
            .insert(&p, &valid.dedupe_key, &draft_limits)
            .await?
        {
            Ok(()) => {
                tracing::info!(proposal = %p.id, kind = %p.kind, company = %p.company_id, "assistant drafted a proposal");
                Ok(p)
            }
            Err(DraftRefusal::TooManyPending(n)) => Err(CoreError::Conflict(format!(
                "{n} proposals for this company are already waiting for a decision"
            ))),
            Err(DraftRefusal::TooManyToday(n)) => Err(CoreError::Conflict(format!(
                "{n} proposals were already drafted for this company today"
            ))),
            Err(DraftRefusal::Duplicate) => Err(CoreError::Conflict(
                "the same change is already waiting for a decision".into(),
            )),
        }
    }

    /// Proposals newest first. Stale pending ones are marked expired first.
    /// Asks nobody's permission: what a person sees goes through the app's
    /// `assistant_staff_proposals`.
    pub async fn staff_proposals(&self, filter: StaffFilter) -> CoreResult<Vec<StaffProposal>> {
        self.inner.staff.expire(None, self.now()).await?;
        self.inner.staff.list(&filter, None).await
    }

    /// [`Assistant::staff_proposals`] of these companies only. The others do
    /// not count towards the limit.
    pub async fn staff_proposals_of(
        &self,
        filter: StaffFilter,
        companies: &[CompanyId],
    ) -> CoreResult<Vec<StaffProposal>> {
        self.inner.staff.expire(None, self.now()).await?;
        self.inner.staff.list(&filter, Some(companies)).await
    }

    pub async fn staff_proposal(&self, id: StaffProposalId) -> CoreResult<StaffProposal> {
        self.inner
            .staff
            .get(id)
            .await?
            .ok_or_else(|| CoreError::not_found("staff proposal", id))
    }

    /// Mark every pending proposal past its expiry as expired. Returns how many.
    pub async fn expire_staff_proposals(&self) -> CoreResult<u64> {
        self.inner.staff.expire(None, self.now()).await
    }

    /// A human accepts a pending proposal. Nothing is applied here: the
    /// returned [`StaffAction`] is for the app to carry out through its
    /// own permissioned commands, then report with
    /// [`Assistant::record_staff_outcome`].
    ///
    /// The draft is checked again against the records first; if what it
    /// was based on changed (instructions edited, budget changed, company
    /// full) it stays pending and `Conflict`/`Invalid` is returned.
    pub async fn accept_staff_proposal(
        &self,
        id: StaffProposalId,
        actor: &Actor,
        note: Option<&str>,
    ) -> CoreResult<AcceptedStaffProposal> {
        let p = self.staff_proposal(id).await?;
        let user = decider(actor, p.company_id)?;
        if p.status == StaffProposalStatus::Pending && p.expires_at > self.now() {
            let again = validate(
                self,
                &StaffDraft {
                    action: p.action.clone(),
                    reason: p.reason.clone(),
                    reason_source: p.reason_source,
                    drafted_by: p.drafted_by,
                },
            )
            .await?;
            if again.action != p.action {
                return Err(CoreError::Conflict(
                    "the records changed since this was proposed; reject it and ask for a new one"
                        .into(),
                ));
            }
        }
        let p = self
            .decide(id, StaffProposalStatus::Accepted, &user, note)
            .await?;
        Ok(AcceptedStaffProposal {
            action: p.action.clone(),
            proposal: p,
        })
    }

    /// A human rejects a pending proposal.
    pub async fn reject_staff_proposal(
        &self,
        id: StaffProposalId,
        actor: &Actor,
        note: Option<&str>,
    ) -> CoreResult<StaffProposal> {
        let p = self.staff_proposal(id).await?;
        let user = decider(actor, p.company_id)?;
        self.decide(id, StaffProposalStatus::Rejected, &user, note)
            .await
    }

    async fn decide(
        &self,
        id: StaffProposalId,
        to: StaffProposalStatus,
        user: &str,
        note: Option<&str>,
    ) -> CoreResult<StaffProposal> {
        let note = clean_note(note);
        match self
            .inner
            .staff
            .decide(id, to, user, note.as_deref(), self.now())
            .await?
        {
            None => Err(CoreError::not_found("staff proposal", id)),
            Some(Decided::Done(p)) => {
                tracing::info!(proposal = %id, status = %to, "staff proposal decided");
                Ok(p)
            }
            Some(Decided::NotPending(p)) => Err(CoreError::Conflict(format!(
                "this proposal was already {}",
                p.status
            ))),
            Some(Decided::Expired) => Err(CoreError::Conflict(
                "this proposal expired before it was decided".into(),
            )),
        }
    }

    /// The app reports what happened when it carried out an accepted
    /// proposal: `Ok(note)` when applied, `Err(why)` when it failed. Once
    /// only; `Conflict` if the proposal is not accepted or already has an
    /// outcome.
    pub async fn record_staff_outcome(
        &self,
        id: StaffProposalId,
        outcome: Result<String, String>,
    ) -> CoreResult<StaffProposal> {
        let (result, note) = match outcome {
            Ok(n) => (ApplyResult::Applied, n),
            Err(n) => (ApplyResult::Failed, n),
        };
        let note = crate::action::clip(note.trim(), 1_000);
        if !self
            .inner
            .staff
            .outcome(id, result, &note, self.now())
            .await?
        {
            let p = self.staff_proposal(id).await?;
            return Err(CoreError::Conflict(match p.apply_result {
                Some(r) => format!("this proposal's outcome was already recorded ({r})"),
                None => format!("this proposal is {}, not accepted", p.status),
            }));
        }
        self.staff_proposal(id).await
    }
}
