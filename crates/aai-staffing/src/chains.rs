//! Chain commands of [`StaffingService`]: read, check, save, apply to a
//! company, undo, and the model list for the editor's palette.

use crate::chain::{Chain, StoredChain};
use crate::check::{
    AccountIndex, EligibilityReport, SaveResult, SkippedEmployee, account_index,
    eligibility_report, validate_chain,
};
use crate::eligibility::{PolicySnapshot, StaffingSubject};
use crate::facts::ModelCatalogue;
use crate::service::{StaffingService, require_company_human, text};
use crate::tier::Tier;
use crate::{StaffingError, StaffingResult};
use aai_core::id::{AccountId, EmployeeId};
use aai_security::Actor;
use chrono::Utc;
use serde::{Deserialize, Serialize};

/// `ModelOption` of the editor: one model on one account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelOption {
    pub provider: String,
    pub provider_name: String,
    pub account_id: AccountId,
    pub account_name: String,
    pub model_id: String,
    pub display_name: String,
    /// The owner's tier from staffing (not the registry's 1-5 rating).
    pub tier: Tier,
    pub local: bool,
    /// Always true here: the catalogue lists connected, enabled models only.
    pub available: bool,
}

impl StaffingService {
    pub async fn chain(&self, employee: EmployeeId) -> StaffingResult<Option<StoredChain>> {
        self.store.current_chain(employee).await
    }

    /// Newest first.
    pub async fn chain_history(&self, employee: EmployeeId) -> StaffingResult<Vec<StoredChain>> {
        self.store.chain_history(employee).await
    }

    /// The palette: every connected model with its tier.
    pub async fn model_options(
        &self,
        catalogue: &dyn ModelCatalogue,
    ) -> StaffingResult<Vec<ModelOption>> {
        let book = self.tier_book().await?;
        let mut out: Vec<ModelOption> = catalogue
            .available_models()
            .into_iter()
            .map(|m| ModelOption {
                tier: book.tier_of(&m.facts.key),
                provider: m.facts.key.provider,
                provider_name: m.provider_name,
                account_id: m.account_id,
                account_name: m.account_name,
                model_id: m.facts.key.model_id,
                display_name: m.facts.display_name,
                local: m.facts.local,
                available: true,
            })
            .collect();
        out.sort_by(|a, b| {
            (&a.provider, &a.model_id, a.account_id).cmp(&(&b.provider, &b.model_id, b.account_id))
        });
        Ok(out)
    }

    /// The editor's per-block verdicts for an unsaved chain.
    pub async fn eligibility_report(
        &self,
        employee: EmployeeId,
        chain: &Chain,
        catalogue: &dyn ModelCatalogue,
    ) -> StaffingResult<EligibilityReport> {
        let subject = &self.store.load_subject(employee).await?;
        let (snap, accounts) = self.context(subject, catalogue).await?;
        Ok(eligibility_report(
            chain,
            subject,
            &snap,
            &accounts,
            &snap.requirements,
        ))
    }

    /// Validate and save `chain` as the next version. `expected_version` is
    /// the version the editor loaded (`None` if there was none).
    pub async fn save_chain(
        &self,
        actor: &Actor,
        employee: EmployeeId,
        chain: &Chain,
        expected_version: Option<i64>,
        note: &str,
        catalogue: &dyn ModelCatalogue,
    ) -> StaffingResult<StoredChain> {
        let subject = &self.store.load_subject(employee).await?;
        let by = require_company_human(actor, subject.company_id, "change a fallback chain")?;
        let note = text("note", note, false)?;
        self.check(subject, chain, catalogue).await?;
        self.store
            .save_chain(chain, expected_version, &by, &note, None, Utc::now())
            .await
    }

    /// Apply one chain to several employees (the editor's "company" scope).
    /// Each is checked on its own; one that fails the check, or whose chain
    /// changed meanwhile, is skipped with the reason. A storage error stops
    /// the apply and is returned.
    pub async fn save_chain_for_many(
        &self,
        actor: &Actor,
        employees: &[EmployeeId],
        chain: &Chain,
        note: &str,
        catalogue: &dyn ModelCatalogue,
    ) -> StaffingResult<SaveResult> {
        let subjects = &self.load_subjects(employees).await?;
        let note = text("note", note, false)?;
        let mut result = SaveResult::default();
        for subject in subjects {
            let by = require_company_human(actor, subject.company_id, "change a fallback chain")?;
            let own = Chain {
                employee_id: subject.employee_id,
                ..chain.clone()
            };
            let skip = |reason: String| SkippedEmployee {
                employee_name: subject.name.clone(),
                reason,
            };
            if let Err(e) = self.check(subject, &own, catalogue).await {
                match e {
                    StaffingError::ChainRejected(_) => {
                        result.skipped.push(skip(e.to_string()));
                        continue;
                    }
                    other => return Err(other),
                }
            }
            let current = self.store.current_chain(subject.employee_id).await?;
            let expected = current.map(|c| c.version);
            match self
                .store
                .save_chain(&own, expected, &by, &note, None, Utc::now())
                .await
            {
                Ok(_) => result.saved += 1,
                Err(e @ StaffingError::Conflict(_)) => result.skipped.push(skip(e.to_string())),
                Err(other) => return Err(other),
            }
        }
        Ok(result)
    }

    /// Undo: save version `to_version` again as a new version. It is checked
    /// again first, because tiers or connected models may have changed.
    pub async fn revert_chain(
        &self,
        actor: &Actor,
        employee: EmployeeId,
        to_version: i64,
        expected_version: Option<i64>,
        catalogue: &dyn ModelCatalogue,
    ) -> StaffingResult<StoredChain> {
        let subject = &self.store.load_subject(employee).await?;
        let by = require_company_human(actor, subject.company_id, "undo a fallback chain change")?;
        let old = self
            .store
            .chain_version(subject.employee_id, to_version)
            .await?
            .ok_or_else(|| StaffingError::NotFound(format!("chain version {to_version}")))?;
        self.check(subject, &old.chain, catalogue).await?;
        let note = format!("restored version {to_version}");
        self.store
            .save_chain(
                &old.chain,
                expected_version,
                &by,
                &note,
                Some(to_version),
                Utc::now(),
            )
            .await
    }

    async fn context(
        &self,
        subject: &StaffingSubject,
        catalogue: &dyn ModelCatalogue,
    ) -> StaffingResult<(PolicySnapshot, AccountIndex)> {
        let snap = self
            .snapshot_of(std::slice::from_ref(subject), catalogue)
            .await?;
        let accounts = account_index(&catalogue.available_models());
        Ok((snap, accounts))
    }

    pub(crate) async fn check(
        &self,
        subject: &StaffingSubject,
        chain: &Chain,
        catalogue: &dyn ModelCatalogue,
    ) -> StaffingResult<()> {
        let (snap, accounts) = self.context(subject, catalogue).await?;
        let problems = validate_chain(chain, subject, &snap, &accounts);
        if problems.is_empty() {
            Ok(())
        } else {
            Err(StaffingError::ChainRejected(problems))
        }
    }
}
