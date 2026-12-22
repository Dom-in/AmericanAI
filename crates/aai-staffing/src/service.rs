//! The staffing API the app commands call.
//!
//! Every change (tiers, requirements, hints, overrides, chains) needs a
//! person: an [`Actor::Human`], which only a verified session can produce.
//! An AI employee, the system or a paired device is refused. Tiers,
//! requirements and hints apply to the whole installation, so they need an
//! owner or admin; overrides and chains need a non-viewer with access to the
//! employee's company. Proposals and eligibility are read-only.

use crate::eligibility::{Eligibility, PolicySnapshot, StaffingSubject, UnratedOverride};
use crate::facts::{ModelCatalogue, ModelKey, ReviewStatsSource, facts_by_key};
use crate::position::{Position, Requirements};
use crate::propose::{ChainProposal, ProposalPrefs, propose_chain, propose_for_company};
use crate::store::{ActingHuman, StaffingStore};
use crate::suggest::{FamilyHint, SuggestRules, TierSuggestion, suggest_tier, validate_hints};
use crate::tier::{Tier, TierAssignment, TierBook, TierChange};
use crate::{StaffingError, StaffingResult};
use aai_core::id::{CompanyId, EmployeeId};
use aai_security::{Actor, Role};
use aai_storage::Db;
use chrono::Utc;
use serde::{Deserialize, Serialize};

pub const REQUIREMENTS_KEY: &str = "requirements";
pub const FAMILY_HINTS_KEY: &str = "family_hints";
pub const SUGGEST_RULES_KEY: &str = "suggest_rules";
/// Longest override reason or note accepted.
pub const MAX_TEXT: usize = 2_000;

fn human<'a>(actor: &'a Actor, what: &str) -> StaffingResult<&'a aai_security::HumanActor> {
    actor.human().ok_or_else(|| {
        StaffingError::PermissionDenied(format!(
            "only a person can {what}; a {} actor cannot",
            actor.kind().as_str()
        ))
    })
}

fn acting(h: &aai_security::HumanActor) -> ActingHuman {
    ActingHuman {
        user_id: h.user_id().to_string(),
        session_id: h.session_id().to_string(),
    }
}

/// An owner or admin: changes that apply to every company.
pub fn require_installation_human(actor: &Actor, what: &str) -> StaffingResult<ActingHuman> {
    let h = human(actor, what)?;
    if !h.role().is_installation_wide() {
        return Err(StaffingError::PermissionDenied(format!(
            "only an owner or admin can {what}"
        )));
    }
    Ok(acting(h))
}

/// A non-viewer with access to `company`.
pub fn require_company_human(
    actor: &Actor,
    company: CompanyId,
    what: &str,
) -> StaffingResult<ActingHuman> {
    let h = human(actor, what)?;
    if h.role() == Role::Viewer {
        return Err(StaffingError::PermissionDenied(format!(
            "a viewer cannot {what}"
        )));
    }
    if !h.scope().contains(company) {
        return Err(StaffingError::PermissionDenied(format!(
            "you do not have access to this company, so you cannot {what}"
        )));
    }
    Ok(acting(h))
}

pub(crate) fn text(field: &str, value: &str, required: bool) -> StaffingResult<String> {
    let v = value.trim();
    if required && v.is_empty() {
        return Err(StaffingError::Invalid(format!("{field} must not be empty")));
    }
    if v.chars().count() > MAX_TEXT {
        return Err(StaffingError::Invalid(format!(
            "{field} is longer than {MAX_TEXT} characters"
        )));
    }
    Ok(v.to_string())
}

/// One connected model and whether an employee may use it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelEligibility {
    pub model: ModelKey,
    pub display_name: String,
    pub tier: Tier,
    pub eligibility: Eligibility,
}

/// A suggestion next to the tier currently in force.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SuggestionRow {
    pub current: Tier,
    pub suggestion: TierSuggestion,
}

#[derive(Clone)]
pub struct StaffingService {
    pub(crate) store: StaffingStore,
}

impl StaffingService {
    pub fn new(db: &Db) -> Self {
        Self {
            store: StaffingStore::new(db.pool().clone()),
        }
    }

    pub fn store(&self) -> &StaffingStore {
        &self.store
    }

    pub async fn list_tiers(&self) -> StaffingResult<Vec<TierAssignment>> {
        self.store.tiers().await
    }

    pub async fn tier_book(&self) -> StaffingResult<TierBook> {
        Ok(TierBook::from_assignments(&self.store.tiers().await?))
    }

    /// Set a model's tier; `Unrated` clears it.
    pub async fn set_tier(
        &self,
        actor: &Actor,
        model: &ModelKey,
        tier: Tier,
        note: &str,
    ) -> StaffingResult<TierChange> {
        let by = require_installation_human(actor, "set a model's tier")?;
        if model.is_blank() {
            return Err(StaffingError::Invalid("name the provider and model".into()));
        }
        let note = text("note", note, false)?;
        self.store
            .set_tier(model, tier, &by, &note, Utc::now())
            .await
    }

    pub async fn tier_history(&self, model: &ModelKey) -> StaffingResult<Vec<TierChange>> {
        self.store.tier_log(model).await
    }

    pub async fn requirements(&self) -> StaffingResult<Requirements> {
        Ok(self
            .store
            .setting(REQUIREMENTS_KEY)
            .await?
            .unwrap_or_default())
    }

    pub async fn set_requirements(&self, actor: &Actor, reqs: &Requirements) -> StaffingResult<()> {
        let by = require_installation_human(actor, "change position requirements")?;
        reqs.validate()?;
        self.store
            .put_setting(REQUIREMENTS_KEY, reqs, &by, Utc::now())
            .await
    }

    /// The owner's family hints. Empty unless the owner wrote some.
    pub async fn family_hints(&self) -> StaffingResult<Vec<FamilyHint>> {
        Ok(self
            .store
            .setting(FAMILY_HINTS_KEY)
            .await?
            .unwrap_or_default())
    }

    pub async fn set_family_hints(
        &self,
        actor: &Actor,
        hints: &[FamilyHint],
    ) -> StaffingResult<()> {
        let by = require_installation_human(actor, "change family hints")?;
        validate_hints(hints)?;
        self.store
            .put_setting(FAMILY_HINTS_KEY, &hints, &by, Utc::now())
            .await
    }

    pub async fn suggest_rules(&self) -> StaffingResult<SuggestRules> {
        Ok(self
            .store
            .setting(SUGGEST_RULES_KEY)
            .await?
            .unwrap_or_default())
    }

    pub async fn set_suggest_rules(
        &self,
        actor: &Actor,
        rules: &SuggestRules,
    ) -> StaffingResult<()> {
        let by = require_installation_human(actor, "change suggestion thresholds")?;
        rules.validate()?;
        self.store
            .put_setting(SUGGEST_RULES_KEY, rules, &by, Utc::now())
            .await
    }

    /// A suggestion for every connected model. Nothing is applied.
    pub async fn suggest_tiers(
        &self,
        catalogue: &dyn ModelCatalogue,
        stats: &dyn ReviewStatsSource,
    ) -> StaffingResult<Vec<SuggestionRow>> {
        let book = self.tier_book().await?;
        let hints = self.family_hints().await?;
        let rules = self.suggest_rules().await?;
        let mut facts: Vec<_> = facts_by_key(&catalogue.available_models())
            .into_values()
            .collect();
        facts.sort_by(|a, b| a.key.cmp(&b.key));
        Ok(facts
            .iter()
            .map(|f| SuggestionRow {
                current: book.tier_of(&f.key),
                suggestion: suggest_tier(
                    &f.key,
                    Some(f),
                    stats.review_stats(&f.key).as_ref(),
                    &hints,
                    &rules,
                ),
            })
            .collect())
    }

    /// Let an unrated model fill `subject`'s boss position. Needs a person
    /// and a reason; recorded with who and when.
    pub async fn grant_override(
        &self,
        actor: &Actor,
        employee: EmployeeId,
        model: &ModelKey,
        reason: &str,
    ) -> StaffingResult<UnratedOverride> {
        let subject = &self.store.load_subject(employee).await?;
        let by = require_company_human(actor, subject.company_id, "override a staffing rule")?;
        let reason = text("the reason", reason, true)?;
        if model.is_blank() {
            return Err(StaffingError::Invalid("name the provider and model".into()));
        }
        if subject.position == Position::Specialist {
            return Err(StaffingError::Invalid(
                "a specialist can already use unrated models; no override is needed".into(),
            ));
        }
        let tier = self.tier_book().await?.tier_of(model);
        if tier != Tier::Unrated {
            return Err(StaffingError::Invalid(format!(
                "{model} is rated {}; an override only applies to unrated models (change its tier instead)",
                tier.label()
            )));
        }
        let o = UnratedOverride {
            id: uuid::Uuid::now_v7().to_string(),
            employee_id: subject.employee_id,
            model: model.clone(),
            reason,
            granted_by: by.user_id,
            session_id: by.session_id,
            granted_at: crate::store::stored_time(Utc::now()),
            revoked_at: None,
            revoked_by: None,
            revoke_reason: None,
            // What it is for: a boss position on an unrated model, no more.
            accepts: vec!["unrated_boss".into()],
        };
        self.store.insert_override(&o).await?;
        Ok(o)
    }

    pub async fn revoke_override(
        &self,
        actor: &Actor,
        employee: EmployeeId,
        override_id: &str,
        reason: &str,
    ) -> StaffingResult<()> {
        let subject = &self.store.load_subject(employee).await?;
        let by = require_company_human(actor, subject.company_id, "revoke a staffing override")?;
        let reason = text("the reason", reason, false)?;
        self.store
            .revoke_override(subject.employee_id, override_id, &by, &reason, Utc::now())
            .await
    }

    pub async fn overrides_of(&self, employee: EmployeeId) -> StaffingResult<Vec<UnratedOverride>> {
        self.store.overrides_of(employee).await
    }

    /// Everything eligibility needs, for the router or a batch of decisions.
    pub async fn snapshot(
        &self,
        employees: &[EmployeeId],
        catalogue: &dyn ModelCatalogue,
    ) -> StaffingResult<PolicySnapshot> {
        let subjects = self.load_subjects(employees).await?;
        self.snapshot_of(&subjects, catalogue).await
    }

    /// Employees as the organisation records them; `NotFound` for an unknown id.
    pub async fn load_subjects(
        &self,
        employees: &[EmployeeId],
    ) -> StaffingResult<Vec<StaffingSubject>> {
        let mut out = Vec::with_capacity(employees.len());
        for e in employees {
            out.push(self.store.load_subject(*e).await?);
        }
        Ok(out)
    }

    pub(crate) async fn snapshot_of(
        &self,
        subjects: &[StaffingSubject],
        catalogue: &dyn ModelCatalogue,
    ) -> StaffingResult<PolicySnapshot> {
        Ok(PolicySnapshot {
            requirements: self.requirements().await?,
            tiers: self.tier_book().await?,
            overrides: self.store.active_overrides().await?,
            subjects: subjects
                .iter()
                .map(|s| (s.employee_id, s.clone()))
                .collect(),
            facts: facts_by_key(&catalogue.available_models()),
        })
    }

    /// Every connected model, with whether `subject` may use it and why not.
    pub async fn eligibility_for(
        &self,
        employee: EmployeeId,
        catalogue: &dyn ModelCatalogue,
    ) -> StaffingResult<Vec<ModelEligibility>> {
        let subject = &self.store.load_subject(employee).await?;
        let snap = self
            .snapshot_of(std::slice::from_ref(subject), catalogue)
            .await?;
        let mut facts: Vec<_> = snap.facts.values().collect();
        facts.sort_by(|a, b| a.key.cmp(&b.key));
        Ok(facts
            .into_iter()
            .map(|f| ModelEligibility {
                model: f.key.clone(),
                display_name: f.display_name.clone(),
                tier: snap.tiers.tier_of(&f.key),
                eligibility: snap.eligible_for(subject, &f.key),
            })
            .collect())
    }

    pub async fn propose_chain(
        &self,
        employee: EmployeeId,
        catalogue: &dyn ModelCatalogue,
        stats: &dyn ReviewStatsSource,
        prefs: &ProposalPrefs,
    ) -> StaffingResult<ChainProposal> {
        let subject = &self.store.load_subject(employee).await?;
        let snap = self
            .snapshot_of(std::slice::from_ref(subject), catalogue)
            .await?;
        Ok(propose_chain(
            subject,
            &catalogue.available_models(),
            &snap,
            stats,
            prefs,
        ))
    }

    /// Proposals for every employee given (a whole company). Nothing is saved.
    pub async fn propose_for_company(
        &self,
        employees: &[EmployeeId],
        catalogue: &dyn ModelCatalogue,
        stats: &dyn ReviewStatsSource,
        prefs: &ProposalPrefs,
    ) -> StaffingResult<Vec<ChainProposal>> {
        let subjects = &self.load_subjects(employees).await?;
        let snap = self.snapshot_of(subjects, catalogue).await?;
        let available = catalogue.available_models();
        Ok(propose_for_company(
            subjects, &available, &snap, stats, prefs,
        ))
    }
}
