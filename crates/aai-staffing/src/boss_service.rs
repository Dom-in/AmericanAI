//! Boss set-up commands of [`StaffingService`]: the company setting, a boss's
//! proposals for its hires, and the owner's decisions on them.

use crate::boss::{
    BossAssignment, BossOutcome, BossProposal, BossSetupMode, MAX_BOSS_RETRIES, ProposalStatus,
    boss_authority,
};
use crate::boss_store::Recorded;
use crate::eligibility::StaffingSubject;
use crate::facts::ModelCatalogue;
use crate::service::{StaffingService, require_company_human, text};
use crate::store::{ActingHuman, stored_time};
use crate::{StaffingError, StaffingResult};
use aai_core::id::{CompanyId, EmployeeId};
use aai_security::Actor;
use chrono::Utc;

/// Settings key of a company's [`BossSetupMode`].
pub fn boss_setup_key(company: CompanyId) -> String {
    format!("boss_setup:{company}")
}

impl StaffingService {
    /// The company's "Boss sets up models and fallbacks" setting (default: ask me).
    pub async fn boss_setup_mode(&self, company: CompanyId) -> StaffingResult<BossSetupMode> {
        Ok(self
            .store
            .setting(&boss_setup_key(company))
            .await?
            .unwrap_or_default())
    }

    pub async fn set_boss_setup_mode(
        &self,
        actor: &Actor,
        company: CompanyId,
        mode: BossSetupMode,
    ) -> StaffingResult<()> {
        let by = require_company_human(actor, company, "change how bosses set up models")?;
        self.store
            .put_setting(&boss_setup_key(company), &mode, &by, Utc::now())
            .await
    }

    /// A boss proposes a model and fallback chain for one hire. `actor` must
    /// be the boss itself (`Actor::Employee(boss_id)`). Boss and hire are
    /// loaded from the organisation's records, never taken from the caller.
    /// `pool` is the owner's connected pool, the only models the boss may use.
    pub async fn submit_boss_assignment(
        &self,
        actor: &Actor,
        boss_id: EmployeeId,
        assignment: &BossAssignment,
        pool: &dyn ModelCatalogue,
    ) -> StaffingResult<BossOutcome> {
        if *actor != Actor::Employee(boss_id) {
            return Err(StaffingError::PermissionDenied(
                "a boss proposal must come from the boss itself".into(),
            ));
        }
        let boss = &self.store.load_subject(boss_id).await?;
        let hire = &self.store.load_subject(assignment.hire_id).await?;
        let mode = self.boss_setup_mode(boss.company_id).await?;
        if mode == BossSetupMode::Off {
            return Ok(BossOutcome::Off {
                message:
                    "In this company the owner sets up models and fallbacks; do not propose any."
                        .into(),
            });
        }
        let used = self.store.rejected_count(hire.employee_id).await?;
        if used >= MAX_BOSS_RETRIES {
            return Ok(limit_reached(hire));
        }
        let reason = text("the reason", &assignment.reason, false)?;
        let mut problems = boss_authority(boss, hire);
        if assignment.chain.employee_id != hire.employee_id {
            problems.push("the chain's employee_id must be the hire's id".into());
        }
        if problems.is_empty()
            && let Err(e) = self.check(hire, &assignment.chain, pool).await
        {
            match e {
                StaffingError::ChainRejected(list) => {
                    problems.extend(list.iter().map(ToString::to_string));
                }
                other => return Err(other),
            }
        }
        let now = stored_time(Utc::now());
        let mut p = BossProposal {
            id: uuid::Uuid::now_v7().to_string(),
            company_id: boss.company_id,
            boss_id: boss.employee_id,
            hire_id: hire.employee_id,
            chain: assignment.chain.clone(),
            reason,
            status: ProposalStatus::Pending,
            problems: Vec::new(),
            chain_version: None,
            created_at: now,
            decided_by: None,
            decided_at: None,
            decision_note: None,
        };
        if !problems.is_empty() {
            p.status = ProposalStatus::Rejected;
            p.problems = problems.clone();
            let recorded = self
                .store
                .insert_boss_proposal(&p, Some(MAX_BOSS_RETRIES), None)
                .await?;
            if recorded == Recorded::LimitReached {
                return Ok(limit_reached(hire));
            }
            return Ok(BossOutcome::Rejected {
                proposal_id: p.id,
                problems,
                retries_left: MAX_BOSS_RETRIES.saturating_sub(used + 1),
            });
        }
        if mode == BossSetupMode::AskMe {
            let recorded = self
                .store
                .insert_boss_proposal(&p, Some(MAX_BOSS_RETRIES), None)
                .await?;
            if recorded == Recorded::LimitReached {
                return Ok(limit_reached(hire));
            }
            return Ok(BossOutcome::Pending { proposal_id: p.id });
        }
        // Auto within rules: the chain and its record are written together.
        let by = ActingHuman {
            user_id: format!("employee:{}", boss.employee_id),
            session_id: BossSetupMode::AutoWithinRules.as_str().into(),
        };
        let note = format!("set up by {} (auto within rules)", boss.name);
        p.status = ProposalStatus::Applied;
        p.decided_by = Some(by.user_id.clone());
        p.decided_at = Some(now);
        match self
            .store
            .insert_boss_proposal(&p, None, Some((&by, &note)))
            .await?
        {
            Recorded::Stored {
                chain_version: Some(version),
            } => Ok(BossOutcome::Applied {
                proposal_id: p.id,
                version,
            }),
            other => Err(StaffingError::Conflict(format!(
                "the proposal was not applied: {other:?}"
            ))),
        }
    }

    /// Every proposal of the company, newest first.
    pub async fn boss_proposals(&self, company: CompanyId) -> StaffingResult<Vec<BossProposal>> {
        self.store.boss_proposals(company).await
    }

    /// The owner approves or declines a pending proposal. The hire is
    /// loaded from the proposal's record; approval checks the chain against
    /// today's rules, then the pending check, the chain save and the decision
    /// happen in one transaction.
    pub async fn decide_boss_proposal(
        &self,
        actor: &Actor,
        proposal_id: &str,
        approve: bool,
        note: &str,
        pool: &dyn ModelCatalogue,
    ) -> StaffingResult<BossProposal> {
        let p = self
            .store
            .boss_proposal(proposal_id)
            .await?
            .ok_or_else(|| StaffingError::NotFound(format!("boss proposal {proposal_id}")))?;
        let hire = &self.store.load_subject(p.hire_id).await?;
        let by = require_company_human(actor, hire.company_id, "decide on a boss proposal")?;
        let note = text("note", note, false)?;
        if approve {
            self.check(hire, &p.chain, pool).await?;
        }
        self.store
            .decide_boss_proposal(
                proposal_id,
                hire.employee_id,
                approve,
                &by,
                &note,
                Utc::now(),
            )
            .await?;
        self.store
            .boss_proposal(proposal_id)
            .await?
            .ok_or_else(|| StaffingError::NotFound(format!("boss proposal {proposal_id}")))
    }

    /// The owner lets bosses try again for `hire` after the retry limit.
    pub async fn reset_boss_retries(&self, actor: &Actor, hire: EmployeeId) -> StaffingResult<()> {
        let hire = self.store.load_subject(hire).await?;
        require_company_human(actor, hire.company_id, "reset a boss's retries")?;
        self.store.reset_boss_retries(hire.employee_id).await
    }
}

fn limit_reached(hire: &StaffingSubject) -> BossOutcome {
    BossOutcome::RetryLimitReached {
        message: format!(
            "{MAX_BOSS_RETRIES} proposals for {} were rejected; stop proposing and ask the owner to set up this hire",
            hire.name
        ),
    }
}
