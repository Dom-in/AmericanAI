//! Hiring from a job profile: preview, the models a hire may run on, and the
//! owner's confirmed hire (aai-jobs WIRING.md §1 and §3).
//!
//! Nothing here hires on its own: [`AppCore::job_hire_confirm`] runs only
//! for a signed-in owner or admin (a real click in the Hire dialog) and is
//! the only place `Approver::Owner` is passed.
//!
//! An unrated model never meets a job's minimum level. The person hiring may
//! still choose one, knowingly ([`ProfileHire::accept_unrated`]), when the
//! missing rating is the only thing against it; that choice is audited.
//! The same goes for any model only advice is against (a level below the
//! job's, no tool support, a small context, no image input):
//! [`HireModelOption::warning_choice`], chosen with
//! [`ProfileHire::accept_warnings`] and audited with the warning shown.
//! A connection that is not ready stays unusable. Nothing that chooses on
//! its own may take such a model: [`HireModelOption::eligible`] stays false.

use super::tool_check::{CheckCost, ToolsTested, check_cost};
use super::{OrgJobs, jobs_err};
use crate::AppCore;
use crate::change_audit::ChangeRecord;
use crate::model_probe::tool_checks_of;
use aai_core::id::{AccountId, CompanyId, DepartmentId, EmployeeId};
use aai_core::{CoreError, CoreResult};
use aai_jobs::{AnalysisPurpose, HireProposal, JobProfile, propose_hire};
use aai_org::{Approver, RecruitmentDecision, RecruitmentRequest};
use aai_security::{Actor, Role};
use aai_staffing::{
    Chain, ChainStep, ConnectedPool, ConnectionKind, ConnectionStatus, Eligibility,
    FailureCondition, Position, StaffingSubject, Support, Tier, TryStep, TryTarget,
};
use serde::{Deserialize, Serialize};

/// What the Hire dialog shows before the owner confirms.
#[derive(Debug, Clone, Serialize)]
pub struct HirePreview {
    pub proposal: HireProposal,
    /// aai-org's verdict on the request, without hiring.
    pub decision: RecruitmentDecision,
}

/// One connected model for a hire, with the verdict.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HireModelOption {
    pub provider: String,
    pub model_id: String,
    pub account_id: AccountId,
    pub display_name: String,
    /// e.g. "Anthropic, Work key".
    pub source_label: String,
    pub tier: Tier,
    pub vision: bool,
    pub local: bool,
    pub eligible: bool,
    /// Not eligible only because nobody has rated it yet: the person hiring
    /// may choose it with [`ProfileHire::accept_unrated`].
    pub unrated_choice: bool,
    /// Not eligible, but only advice is against it (`reason` says what may
    /// not work): the person hiring may choose it with
    /// [`ProfileHire::accept_warnings`]. True whenever `unrated_choice` is.
    pub warning_choice: bool,
    /// Nobody knows whether it can use tools (or an earlier check failed) and
    /// nothing but that, and perhaps a missing rating, is against it: the
    /// person may have it checked ([`AppCore::check_model_tools`]).
    pub can_check_tools: bool,
    /// The last check of its tool use, when that is what counts.
    pub tools_tested: Option<ToolsTested>,
    /// What a check would cost, when one may be asked for.
    pub check_cost: Option<CheckCost>,
    pub reason: Option<String>,
}

/// One model on one connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HireModelRef {
    pub provider: String,
    pub model_id: String,
    pub account_id: AccountId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatedPurpose {
    pub purpose: AnalysisPurpose,
    pub statement: String,
    pub rights_confirmed: bool,
}

/// What the owner confirmed in the Hire dialog.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProfileHire {
    pub profile_id: String,
    pub profile_version: i64,
    pub company_id: CompanyId,
    pub department_id: Option<DepartmentId>,
    /// `None`: the department's head (the recruitment engine decides).
    pub manager_id: Option<EmployeeId>,
    pub name: Option<String>,
    pub model: HireModelRef,
    /// Required when the profile has `requires_authorisation`.
    pub stated_purpose: Option<StatedPurpose>,
    /// The person was told that `model` is not rated yet and chose it anyway.
    #[serde(default)]
    pub accept_unrated: bool,
    /// The person was shown `model`'s warnings (`HireModelOption::reason`)
    /// and chose it anyway. Also accepts an unrated model.
    #[serde(default)]
    pub accept_warnings: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum HireOutcome {
    Hired {
        employee_id: EmployeeId,
        employee_name: String,
        tools_withheld: Vec<String>,
        /// Recommended skills of the company's hiring option that were
        /// switched on for the new employee (see `jobs::market`).
        skills_assigned: Vec<String>,
        /// Recommended skills that could not be switched on, with why.
        skills_skipped: Vec<String>,
    },
    UseExisting {
        employee_id: EmployeeId,
        employee_name: String,
        reason: String,
    },
    NeedsApproval {
        reason: String,
    },
    Denied {
        reason: String,
    },
}

/// A signed-in owner or admin with `company` in scope.
pub(crate) fn hiring_human(actor: &Actor, company: CompanyId) -> CoreResult<()> {
    let Some(human) = actor.human() else {
        return Err(CoreError::PermissionDenied(
            "only a person signed in to the app can hire from a job profile".into(),
        ));
    };
    if !matches!(human.role(), Role::Owner | Role::Admin) {
        return Err(CoreError::PermissionDenied(format!(
            "a {} cannot hire employees",
            human.role().as_str()
        )));
    }
    if !human.scope().contains(company) {
        return Err(CoreError::PermissionDenied(
            "this company is outside your access".into(),
        ));
    }
    Ok(())
}

fn to_recruitment(proposal: &HireProposal) -> CoreResult<RecruitmentRequest> {
    let json = serde_json::to_value(&proposal.request)
        .map_err(|e| CoreError::Internal(format!("hire request: {e}")))?;
    let mut request: RecruitmentRequest = serde_json::from_value(json)
        .map_err(|e| CoreError::Internal(format!("hire request: {e}")))?;
    request.approval_policy = Some(proposal.approval_policy);
    Ok(request)
}

fn check_purpose(profile: &JobProfile, purpose: Option<&StatedPurpose>) -> CoreResult<()> {
    if !profile.spec.requires_authorisation {
        return Ok(());
    }
    let Some(p) = purpose else {
        return Err(CoreError::Invalid(format!(
            "a {} needs your stated purpose and your confirmation that you may analyse the files",
            profile.title()
        )));
    };
    if !p.rights_confirmed {
        return Err(CoreError::Invalid(
            "confirm that you have the right to analyse the files".into(),
        ));
    }
    let n = p.statement.trim().chars().count();
    if !(15..=2000).contains(&n) {
        return Err(CoreError::Invalid(
            "the purpose statement must be 15 to 2000 characters".into(),
        ));
    }
    Ok(())
}

impl AppCore {
    pub(super) async fn hire_proposal_for(
        &self,
        profile: &JobProfile,
        company: CompanyId,
        department: Option<DepartmentId>,
    ) -> CoreResult<HireProposal> {
        propose_hire(&OrgJobs(self.org.clone()), profile, company, department)
            .await
            .map_err(jobs_err)
    }

    /// The proposal and aai-org's decision for hiring `profile_id`, without hiring.
    pub async fn job_hire_preview(
        &self,
        profile_id: &str,
        company: CompanyId,
        department: Option<DepartmentId>,
    ) -> CoreResult<HirePreview> {
        let profile = self.jobs.get(profile_id).await.map_err(jobs_err)?;
        self.check_package_profile(&profile).await?;
        let proposal = self
            .hire_proposal_for(&profile, company, department)
            .await?;
        let decision = self
            .org
            .recruiter()
            .evaluate(to_recruitment(&proposal)?)
            .await?;
        Ok(HirePreview { proposal, decision })
    }

    /// Every connected model, with whether a hire from `profile_id` may run
    /// on it: the staffing rules for a specialist, the job's minimum tier
    /// (an unrated model never meets it), vision when the job needs it, and
    /// the connection being ready.
    pub async fn job_hire_models(
        &self,
        profile_id: &str,
        company: CompanyId,
    ) -> CoreResult<Vec<HireModelOption>> {
        let profile = self.jobs.get(profile_id).await.map_err(jobs_err)?;
        let pool = self.connected_pool().await?;
        hire_models(self, &profile.spec, company, &pool).await
    }

    /// Hire from a profile as the owner confirmed it. See the module docs.
    pub async fn job_hire_confirm(
        &self,
        actor: &Actor,
        hire: &ProfileHire,
    ) -> CoreResult<HireOutcome> {
        hiring_human(actor, hire.company_id)?;
        let profile = self.jobs.get(&hire.profile_id).await.map_err(jobs_err)?;
        if profile.version != hire.profile_version {
            return Err(CoreError::Conflict(format!(
                "the job profile \"{}\" changed since you opened it; review it again",
                profile.title()
            )));
        }
        let package = self.check_package_profile(&profile).await?;
        check_purpose(&profile, hire.stated_purpose.as_ref())?;
        let pool = self.connected_pool().await?;
        let models = hire_models(self, &profile.spec, hire.company_id, &pool).await?;
        let chosen = models
            .iter()
            .find(|m| m.account_id == hire.model.account_id && m.model_id == hire.model.model_id)
            .ok_or_else(|| {
                CoreError::Invalid(format!(
                    "{} is not connected on that account",
                    hire.model.model_id
                ))
            })?;
        let unrated = !chosen.eligible && chosen.unrated_choice;
        let warned = !chosen.eligible && !unrated && chosen.warning_choice;
        if unrated && !(hire.accept_unrated || hire.accept_warnings) {
            return Err(CoreError::Invalid(format!(
                "{} is not rated yet, so nobody can say how good it is for this job; confirm that you want it anyway",
                chosen.display_name
            )));
        }
        if warned && !hire.accept_warnings {
            return Err(CoreError::Invalid(format!(
                "{} may not work well for this job: {}; confirm that you want it anyway",
                chosen.display_name,
                chosen.reason.clone().unwrap_or_default()
            )));
        }
        if !chosen.eligible && !unrated && !warned {
            return Err(CoreError::Invalid(format!(
                "{} cannot run this job: {}",
                chosen.display_name,
                chosen.reason.clone().unwrap_or_default()
            )));
        }
        let mut proposal = self
            .hire_proposal_for(&profile, hire.company_id, hire.department_id)
            .await?;
        if let Some(name) = hire
            .name
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty())
        {
            proposal = proposal.named(name);
        }
        let mut request = to_recruitment(&proposal)?;
        request.model_policy.preferred_models = vec![hire.model.model_id.clone()];
        let recruiter = self.org.recruiter();
        let ready = match recruiter.evaluate(request).await? {
            RecruitmentDecision::UseExisting { employee, .. } => {
                return Ok(HireOutcome::UseExisting {
                    reason: format!(
                        "{} already covers these skills and is free; assign the work instead",
                        employee.name
                    ),
                    employee_id: employee.id,
                    employee_name: employee.name,
                });
            }
            RecruitmentDecision::Denied { reason, .. } => {
                return Ok(HireOutcome::Denied { reason });
            }
            RecruitmentDecision::NeedsApproval { proposal: p }
            | RecruitmentDecision::Approved { proposal: p } => p,
        };
        let employee = recruiter.execute(&ready, Some(Approver::Owner)).await?;
        crate::ext_agents::confirm_if_owner(
            &self.db,
            actor,
            employee.id,
            &employee.profile.tool_permissions,
        )
        .await;
        if let Some(source) = &package {
            // Their runs are confined to the package's hosts through this
            // record; without it they must not work.
            if let Err(e) = self.record_package_hire(employee.id, source).await {
                self.org.retire_employee(employee.id).await?;
                return Err(e);
            }
        }
        if let Some(p) = hire
            .stated_purpose
            .as_ref()
            .filter(|_| profile.spec.requires_authorisation)
        {
            self.record_change(
                actor,
                ChangeRecord::new("job.hire.stated_purpose", "employee")
                    .id(employee.id)
                    .company(hire.company_id)
                    .details(serde_json::json!({
                        "job": profile.title(),
                        "purpose": p.purpose,
                        "statement": p.statement.trim(),
                        "rights_confirmed": p.rights_confirmed,
                    })),
            )
            .await;
        }
        if unrated {
            self.record_change(
                actor,
                ChangeRecord::new("job.hire.unrated_model", "employee")
                    .id(employee.id)
                    .company(hire.company_id)
                    .details(serde_json::json!({
                        "profile_id": profile.id,
                        "job": profile.title(),
                        "needs": profile.spec.min_tier.as_str(),
                        // What was connected, not what the request called it.
                        "model": {
                            "provider": chosen.provider,
                            "model_id": chosen.model_id,
                            "account_id": chosen.account_id,
                        },
                    })),
            )
            .await;
        }
        if warned {
            self.record_change(
                actor,
                ChangeRecord::new("job.hire.model_with_warnings", "employee")
                    .id(employee.id)
                    .company(hire.company_id)
                    .details(serde_json::json!({
                        "profile_id": profile.id,
                        "job": profile.title(),
                        "warning": chosen.reason,
                        "model": {
                            "provider": chosen.provider,
                            "model_id": chosen.model_id,
                            "account_id": chosen.account_id,
                        },
                    })),
            )
            .await;
        }
        if hire.manager_id.is_some() && hire.manager_id != employee.manager_id {
            self.org
                .change_manager(employee.id, hire.manager_id)
                .await?;
        }
        // The hire runs on the chosen model first, then asks the owner.
        let chain = Chain::new(
            employee.id,
            vec![
                ChainStep::Try(TryStep {
                    id: "hire-model".into(),
                    target: if chosen.local {
                        TryTarget::Local {
                            account_id: chosen.account_id,
                            model_id: chosen.model_id.clone(),
                        }
                    } else {
                        TryTarget::Account {
                            account_id: chosen.account_id,
                            model_id: chosen.model_id.clone(),
                        }
                    },
                    max_attempts: 2,
                    on_failure: vec![FailureCondition::Any],
                }),
                ChainStep::AskOwner {
                    id: "ask-owner".into(),
                },
            ],
        );
        self.staffing
            .save_chain_accepting(
                actor,
                employee.id,
                &chain,
                None,
                &if unrated {
                    format!(
                        "hired as {}, on a model that is not rated yet",
                        profile.title()
                    )
                } else if warned {
                    format!(
                        "hired as {}, on a model you were warned about",
                        profile.title()
                    )
                } else {
                    format!("hired as {}", profile.title())
                },
                &pool,
                unrated || warned,
            )
            .await
            .map_err(|e| {
                CoreError::Invalid(format!(
                    "{} was hired, but the model could not be saved for them: {e}",
                    employee.name
                ))
            })?;
        let (skills_assigned, skills_skipped) = self
            .assign_recommended_skills(actor, hire.company_id, &profile.id, employee.id)
            .await?;
        Ok(HireOutcome::Hired {
            employee_id: employee.id,
            employee_name: employee.name,
            tools_withheld: proposal.tools_withheld,
            skills_assigned,
            skills_skipped,
        })
    }
}

/// Every connected model with whether a hire for `spec` may run on it.
/// Also used for an agent profile that is not in the library yet.
pub(super) async fn hire_models(
    core: &AppCore,
    spec: &aai_jobs::JobSpec,
    company: CompanyId,
    pool: &ConnectedPool,
) -> CoreResult<Vec<HireModelOption>> {
    let staffing_err = |e: aai_staffing::StaffingError| CoreError::Storage(e.to_string());
    let tiers = core.staffing.tier_book().await.map_err(staffing_err)?;
    let reqs = core.staffing.requirements().await.map_err(staffing_err)?;
    let checks = tool_checks_of(&core.catalog).await?;
    let min = Tier::parse(spec.min_tier.as_str());
    // A new hire: no overrides apply to it.
    let subject = StaffingSubject {
        employee_id: EmployeeId::new(),
        company_id: company,
        name: spec.title.clone(),
        position: Position::Specialist,
        uses_tools: true,
        needs_vision: spec.needs_vision,
    };
    let mut out: Vec<HireModelOption> = pool
        .entries
        .iter()
        .map(|e| {
            let tier = tiers.tier_of(&e.facts.key);
            let mut local = e.facts.local;
            local |= e.kind == ConnectionKind::Local;
            let mut reasons: Vec<String> = Vec::new();
            // Something no choice can change (the connection is not ready).
            let mut hard = false;
            if e.status != ConnectionStatus::Ready {
                hard = true;
                reasons.push(format!(
                    "the connection is not ready ({})",
                    serde_json::to_value(e.status)
                        .ok()
                        .and_then(|v| v.as_str().map(str::to_string))
                        .unwrap_or_default()
                        .replace('_', " ")
                ));
            }
            // Only while this check is what counts, not the lab's newer probe.
            let tools_tested = checks
                .get(&(e.connection_id, e.facts.key.model_id.clone()))
                .filter(|c| e.facts.probe.and_then(|p| p.tools) == Some(c.passed))
                .map(|c| ToolsTested {
                    passed: c.passed,
                    at: c.checked_at,
                });
            let mut tools_open =
                e.status == ConnectionStatus::Ready && e.facts.capabilities.tools != Support::No;
            if let Eligibility::NotEligible { reasons: r } =
                aai_staffing::eligible(&subject, &e.facts.key, Some(&e.facts), &tiers, &reqs, &[])
            {
                tools_open &= matches!(
                    r.as_slice(),
                    [only] if only.code == "no_tools"
                        || (only.code == "failed_tool_probe" && tools_tested.is_some())
                );
                hard |= !aai_staffing::only_advice(&r);
                reasons.extend(r.into_iter().map(|r| r.message));
            } else {
                tools_open = false;
            }
            // Every other check passed: only the level below is left.
            let unrated = min.is_some() && tier == Tier::Unrated;
            let unrated_choice = reasons.is_empty() && unrated;
            match (min.and_then(Tier::rank), tier.rank()) {
                (Some(need), Some(have)) if have >= need => {}
                // A model nobody has rated may still be chosen; only what else is
                // against it is worth saying.
                (Some(_), _) if unrated && !reasons.is_empty() => {}
                (Some(_), _) => {
                    tools_open &= unrated;
                    reasons.push(format!(
                        "this job needs a {} model or better; this one is {}",
                        spec.min_tier.as_str(),
                        tier.label()
                    ))
                }
                (None, _) => {}
            }
            HireModelOption {
                provider: e.facts.key.provider.clone(),
                model_id: e.facts.key.model_id.clone(),
                account_id: e.connection_id,
                display_name: e.facts.display_name.clone(),
                source_label: format!("{}, {}", e.provider_name, e.connection_name),
                tier,
                vision: e.facts.capabilities.vision == Support::Yes,
                local,
                eligible: reasons.is_empty(),
                unrated_choice,
                warning_choice: !reasons.is_empty() && !hard,
                can_check_tools: tools_open,
                tools_tested,
                check_cost: tools_open
                    .then(|| check_cost(&e.facts.price, local, &e.facts.key.model_id)),
                reason: (!reasons.is_empty()).then(|| reasons.join("; ")),
            }
        })
        .collect();
    out.sort_by(|a, b| {
        (b.eligible, &a.source_label, &a.model_id).cmp(&(a.eligible, &b.source_label, &b.model_id))
    });
    Ok(out)
}
