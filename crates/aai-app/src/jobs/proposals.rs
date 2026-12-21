//! Suggested hires from job profiles.
//!
//! There is no separate store for these: the assistant drafts a hire as a
//! staff proposal (`StaffAction::HireEmployee`) filled from a job profile
//! (aai-jobs WIRING.md §2), so its title is the profile's. A pending hire
//! proposal whose title is a profile's title (compared as `title_key` does)
//! is listed here with that profile's hire proposal; others stay in the
//! assistant's inbox only. Deciding goes through the assistant (a human
//! decision, checked there), and accepting hires through
//! [`AppCore::job_hire_confirm`] with the owner's edits.

use super::{HireOutcome, ProfileHire, jobs_err};
use crate::{AppCore, Readable};
use aai_assistant::{
    StaffAction, StaffFilter, StaffProposal, StaffProposalId, StaffProposalStatus,
};
use aai_core::id::CompanyId;
use aai_core::{CoreError, CoreResult};
use aai_jobs::{HireProposal, JobProfile, title_key};
use aai_security::Actor;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize)]
pub struct SuggestedHire {
    pub id: StaffProposalId,
    pub proposal: HireProposal,
    /// Who drafted it: always the assistant today (for the owner or the CEO).
    pub source: &'static str,
    pub requested_by_name: String,
    /// Why they want the hire. Untrusted text when a model wrote it.
    pub reason: String,
    /// The task the hire is for: staff proposals do not carry one.
    pub task: Option<serde_json::Value>,
    pub created_at: DateTime<Utc>,
    pub status: StaffProposalStatus,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum HireDecision {
    Accept { hire: ProfileHire },
    Reject { reason: Option<String> },
}

fn profile_for<'a>(profiles: &'a [JobProfile], p: &StaffProposal) -> Option<&'a JobProfile> {
    let StaffAction::HireEmployee { title, .. } = &p.action else {
        return None;
    };
    let key = title_key(title);
    profiles.iter().find(|j| title_key(j.title()) == key)
}

impl AppCore {
    /// Pending hire proposals for `company` that name a job profile, newest
    /// first, for whoever may view the company.
    pub async fn job_hire_proposals(
        &self,
        actor: &Actor,
        company: CompanyId,
    ) -> CoreResult<Vec<SuggestedHire>> {
        self.reading(actor, Readable::Company(company)).await?;
        let profiles = self.jobs.list().await.map_err(jobs_err)?;
        let pending = self
            .assistant
            .staff_proposals(StaffFilter {
                status: Some(StaffProposalStatus::Pending),
                company: Some(company),
                limit: 200,
            })
            .await?;
        let mut out = Vec::new();
        for p in pending {
            let Some(profile) = profile_for(&profiles, &p) else {
                continue;
            };
            let StaffAction::HireEmployee { name, .. } = &p.action else {
                continue;
            };
            let mut proposal = self.hire_proposal_for(profile, company, None).await?;
            if !name.trim().is_empty() {
                proposal = proposal.named(name.trim());
            }
            out.push(SuggestedHire {
                id: p.id,
                proposal,
                source: "assistant",
                requested_by_name: "The assistant".into(),
                reason: p.reason.clone(),
                task: None,
                created_at: p.created_at,
                status: p.status,
            });
        }
        Ok(out)
    }

    /// The owner decides a suggested hire. Accepting hires with the owner's
    /// request (which must be for the proposal's company and job) and
    /// records the outcome on the proposal; rejecting records the reason.
    pub async fn job_hire_proposal_decide(
        &self,
        actor: &Actor,
        id: StaffProposalId,
        decision: &HireDecision,
    ) -> CoreResult<Option<HireOutcome>> {
        let p = self.assistant.staff_proposal(id).await?;
        match decision {
            HireDecision::Reject { reason } => {
                self.assistant
                    .reject_staff_proposal(id, actor, reason.as_deref())
                    .await?;
                Ok(None)
            }
            HireDecision::Accept { hire } => {
                let profiles = self.jobs.list().await.map_err(jobs_err)?;
                let profile = profile_for(&profiles, &p).ok_or_else(|| {
                    CoreError::Invalid("this proposal does not name a job profile".into())
                })?;
                if hire.company_id != p.company_id || hire.profile_id != profile.id {
                    return Err(CoreError::Invalid(
                        "the hire must be for the proposal's company and job".into(),
                    ));
                }
                self.assistant
                    .accept_staff_proposal(id, actor, None)
                    .await?;
                let result = self.job_hire_confirm(actor, hire).await;
                let note = match &result {
                    Ok(HireOutcome::Hired { employee_name, .. }) => {
                        Ok(format!("hired {employee_name}"))
                    }
                    Ok(other) => Err(format!("not hired: {}", outcome_text(other))),
                    Err(e) => Err(e.to_string()),
                };
                self.assistant.record_staff_outcome(id, note).await?;
                result.map(Some)
            }
        }
    }
}

fn outcome_text(o: &HireOutcome) -> String {
    match o {
        HireOutcome::Hired { employee_name, .. } => format!("hired {employee_name}"),
        HireOutcome::UseExisting { reason, .. }
        | HireOutcome::NeedsApproval { reason }
        | HireOutcome::Denied { reason } => reason.clone(),
    }
}
