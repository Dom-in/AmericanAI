//! Staffing checks for a position nobody holds yet: the "New company"
//! wizard rates the connected pool for the CEO seat and proposes the boss's
//! fallback chain before the company or its CEO exist.
//!
//! The draft subject is an employee-to-be in `position` that uses tools (a
//! boss always does) and needs no image input. It has no overrides yet: a
//! model only advice is against is reported as a warning
//! ([`aai_staffing::ChainCheck::warnings`]) that the owner may confirm.

use crate::AppCore;
use aai_core::id::{AccountId, CompanyId, EmployeeId};
use aai_core::{CoreError, CoreResult};
use aai_staffing::{
    Chain, ChainCheck, ChainProposal, ChainStep, ConnectedPool, EligibilityReport, ModelCatalogue,
    ModelKey, PolicySnapshot, Position, ProposalPrefs, StaffingError, StaffingSubject,
    account_index, check_chain, eligibility_report, facts_by_key, propose_chain, resolve,
};
use serde::{Deserialize, Serialize};

/// The wizard's draft boss id (the nil UUID), replaced by the real CEO id on create.
pub fn draft_employee_id() -> EmployeeId {
    EmployeeId::from(uuid::Uuid::nil())
}

/// Which pool model is the boss (the wizard's `BossChoice`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BossChoice {
    #[serde(default)]
    pub pool_item_id: String,
    pub account_id: AccountId,
    pub model_id: String,
}

/// A staffing error as the app reports it (the same mapping as the desktop's).
pub(crate) fn staffing_err(e: StaffingError) -> CoreError {
    let message = e.to_string();
    match e {
        StaffingError::Storage(s) => CoreError::from(s),
        StaffingError::NotFound(what) => CoreError::not_found("staffing record", what),
        StaffingError::PermissionDenied(_) => CoreError::PermissionDenied(message),
        StaffingError::Conflict(_) => CoreError::Conflict(message),
        _ => CoreError::Invalid(message),
    }
}

fn draft_subject(position: Position) -> StaffingSubject {
    draft_subject_using(position, true)
}

fn draft_subject_using(position: Position, uses_tools: bool) -> StaffingSubject {
    StaffingSubject {
        employee_id: draft_employee_id(),
        company_id: CompanyId::from(uuid::Uuid::nil()),
        name: format!("New {}", position.as_str()),
        position,
        uses_tools,
        needs_vision: false,
    }
}

impl AppCore {
    async fn draft_snapshot(
        &self,
        subject: &StaffingSubject,
        pool: &ConnectedPool,
    ) -> CoreResult<PolicySnapshot> {
        Ok(PolicySnapshot {
            requirements: self.staffing.requirements().await.map_err(staffing_err)?,
            tiers: self.staffing.tier_book().await.map_err(staffing_err)?,
            overrides: Vec::new(),
            subjects: [(subject.employee_id, subject.clone())].into(),
            facts: facts_by_key(&pool.available_models()),
        })
    }

    /// Per-block verdicts of `chain` for a new employee in `position`.
    pub async fn staffing_draft_report(
        &self,
        position: Position,
        chain: &Chain,
    ) -> CoreResult<EligibilityReport> {
        let subject = draft_subject(position);
        let pool = self.connected_pool().await?;
        let snap = self.draft_snapshot(&subject, &pool).await?;
        let chain = Chain {
            employee_id: subject.employee_id,
            ..chain.clone()
        };
        let accounts = account_index(&pool.available_models());
        Ok(eligibility_report(
            &chain,
            &subject,
            &snap,
            &accounts,
            &snap.requirements,
        ))
    }

    /// Every reason `chain` could not be saved for a new employee in
    /// `position`, with what only advice is against kept apart.
    pub async fn staffing_draft_check(
        &self,
        position: Position,
        chain: &Chain,
    ) -> CoreResult<ChainCheck> {
        let subject = draft_subject(position);
        let pool = self.connected_pool().await?;
        let snap = self.draft_snapshot(&subject, &pool).await?;
        let chain = Chain {
            employee_id: subject.employee_id,
            ..chain.clone()
        };
        let accounts = account_index(&pool.available_models());
        Ok(check_chain(&chain, &subject, &snap, &accounts))
    }

    /// Every connected model the staffing rules allow a new employee in
    /// `position`, in the order "Auto set up" would put them. Nothing is saved.
    pub(crate) async fn staffing_draft_order(
        &self,
        position: Position,
        uses_tools: bool,
    ) -> CoreResult<Vec<ModelKey>> {
        let subject = draft_subject_using(position, uses_tools);
        let pool = self.connected_pool().await?;
        let snap = self.draft_snapshot(&subject, &pool).await?;
        let stats = self.staffing_review_stats().await?;
        let available = pool.available_models();
        let accounts = account_index(&available);
        let prefs = ProposalPrefs {
            max_steps: usize::MAX,
            ..Default::default()
        };
        Ok(propose_chain(&subject, &available, &snap, &stats, &prefs)
            .steps
            .iter()
            .filter_map(ChainStep::as_try)
            .filter_map(|t| resolve(&t.target, &accounts).ok())
            .map(|r| r.key)
            .collect())
    }

    /// "Auto set up" for a new boss: a proposal from connected models only,
    /// with the chosen boss model moved to the front when it is eligible.
    /// Nothing is saved.
    pub async fn staffing_draft_proposal(
        &self,
        position: Position,
        boss: &BossChoice,
    ) -> CoreResult<ChainProposal> {
        let subject = draft_subject(position);
        let pool = self.connected_pool().await?;
        let snap = self.draft_snapshot(&subject, &pool).await?;
        let stats = self.staffing_review_stats().await?;
        let mut proposal = propose_chain(
            &subject,
            &pool.available_models(),
            &snap,
            &stats,
            &ProposalPrefs::default(),
        );
        let is_boss = |s: &ChainStep| {
            s.as_try().is_some_and(|t| {
                t.target.account_id() == Some(boss.account_id)
                    && t.target.model_id() == boss.model_id
            })
        };
        if let Some(i) = proposal.steps.iter().position(is_boss) {
            let step = proposal.steps.remove(i);
            proposal.steps.insert(0, step);
        }
        Ok(proposal)
    }
}
