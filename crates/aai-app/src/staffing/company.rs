//! "New company" wizard: create the company, hire its CEO on the boss model
//! the owner picked, save the boss's fallback chain and the "boss sets up
//! models and fallbacks" setting. Or put the CEO on a coding app signed in
//! with the owner's own account (`boss_app`), which has no fallback chain:
//! it never switches to another model.
//!
//! Everything is checked before anything is created: the boss model must be
//! ready in the connected pool, and the chain must pass the staffing rules
//! for a new CEO. What only advice is against (an unrated model, a tier
//! below a CEO's, a missing capability) passes when the owner confirmed the
//! warnings (`accept_warnings`); the save records it as their choice. A
//! coding app must be one that can
//! plan and answer by itself, and only the owner may choose it. The steps after the company exists
//! (model preference, chain, setting) are separate writes; if one fails the
//! error says the company was created and what is left to set.

use super::draft::{BossChoice, staffing_err};
use crate::AppCore;
use crate::change_audit::ChangeRecord;
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{CoreError, CoreResult};
use aai_org::{Employee, EmployeePatch, NewCompany, NewEmployee, RoleKind, TemplateOptions};
use aai_security::Actor;
use aai_staffing::{
    BossSetupMode, Chain, ChainStep, ChainWarning, ModelCatalogue, Position, StaffingError,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompanyBasics {
    pub name: String,
    #[serde(default)]
    pub mission: String,
    /// `None` for a blank company.
    #[serde(default)]
    pub template_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CreateCompanyRequest {
    pub basics: CompanyBasics,
    /// The boss's model; `None` when the boss works in a coding app.
    #[serde(default)]
    pub boss: Option<BossChoice>,
    /// The coding app (external agent id) the boss works in, instead of a
    /// model. Exactly one of `boss` and `boss_app` is set.
    #[serde(default)]
    pub boss_app: Option<String>,
    /// Its `employee_id` is the draft id; the new CEO's id replaces it.
    /// Not used for a boss on a coding app.
    pub boss_chain: Chain,
    #[serde(default)]
    pub boss_staffing_mode: BossSetupMode,
    /// The owner saw the warnings about the boss's models and keeps them.
    #[serde(default)]
    pub accept_warnings: bool,
    /// The boss's job title in the owner's language, as the screen words it
    /// (like the other default names it sends). `None` or blank: the English
    /// [`DEFAULT_BOSS_TITLE`].
    #[serde(default)]
    pub boss_title: Option<String>,
}

/// The boss's title when the screen sends none.
pub const DEFAULT_BOSS_TITLE: &str = "Chief Executive Officer";

/// The longest boss title kept; a longer one is cut.
const MAX_BOSS_TITLE_CHARS: usize = 80;

/// The title the new boss gets: the one the screen sent, or the default.
fn boss_title(req: &CreateCompanyRequest) -> String {
    let sent = req.boss_title.as_deref().map(str::trim).unwrap_or_default();
    if sent.is_empty() || sent.chars().any(char::is_control) {
        return DEFAULT_BOSS_TITLE.to_string();
    }
    sent.chars().take(MAX_BOSS_TITLE_CHARS).collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatedCompany {
    pub company_id: CompanyId,
    pub name: String,
    /// Employees hired, the CEO included.
    pub hired: usize,
    pub ceo_id: EmployeeId,
}

fn after_create(company: &str, what: &str, e: CoreError) -> CoreError {
    CoreError::Internal(format!(
        "the company \"{company}\" was created, but {what} failed: {e}; set it on the CEO's page"
    ))
}

impl AppCore {
    /// Everything the wizard collected must pass before a company is created.
    /// Returns the warnings the owner confirmed.
    async fn check_boss_request(
        &self,
        actor: &Actor,
        req: &CreateCompanyRequest,
    ) -> CoreResult<Vec<ChainWarning>> {
        if req.basics.name.trim().is_empty() {
            return Err(CoreError::Invalid("the company needs a name".into()));
        }
        let boss = match (&req.boss, &req.boss_app) {
            (Some(boss), None) => boss,
            (None, Some(app)) => return self.check_boss_app(actor, app).await.map(|_| Vec::new()),
            _ => {
                return Err(CoreError::Invalid(
                    "choose one boss: a model or a coding app".into(),
                ));
            }
        };
        let pool = self.connected_pool().await?;
        let listed = pool
            .available_models()
            .into_iter()
            .any(|m| m.account_id == boss.account_id && m.facts.key.model_id == boss.model_id);
        if !listed {
            return Err(CoreError::Invalid(format!(
                "{} is not ready on that connection; choose another boss",
                boss.model_id
            )));
        }
        let boss_first = req.boss_chain.steps.first().and_then(ChainStep::as_try);
        if !boss_first.is_some_and(|t| {
            t.target.account_id() == Some(boss.account_id) && t.target.model_id() == boss.model_id
        }) {
            return Err(CoreError::Invalid(
                "the boss's chain must start with the boss model".into(),
            ));
        }
        let found = self
            .staffing_draft_check(Position::Ceo, &req.boss_chain)
            .await?;
        let say = |p: Vec<aai_staffing::ChainProblem>| {
            p.iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        };
        if !found.problems.is_empty() {
            return Err(staffing_err(StaffingError::Invalid(format!(
                "the boss's chain does not meet the rules for a CEO: {}",
                say(found.problems)
            ))));
        }
        if !found.warnings.is_empty() && !req.accept_warnings {
            return Err(staffing_err(StaffingError::Invalid(format!(
                "confirm that you want these models for the boss anyway: {}",
                say(found.warnings.iter().map(ChainWarning::problem).collect())
            ))));
        }
        Ok(found.warnings)
    }

    /// Create the company with its template (or blank with a CEO) and the CEO.
    async fn create_with_ceo(
        &self,
        actor: &Actor,
        req: &CreateCompanyRequest,
    ) -> CoreResult<(CompanyId, String, Vec<Employee>)> {
        let name = req.basics.name.trim().to_string();
        let mission = req.basics.mission.trim().to_string();
        if let Some(template) = &req.basics.template_id {
            let made = self
                .admin_create_company_from_template(
                    actor,
                    template,
                    TemplateOptions {
                        name: Some(name),
                        mission: (!mission.is_empty()).then_some(mission),
                        ..Default::default()
                    },
                )
                .await?;
            let title = boss_title(req);
            let mut employees = made.employees;
            // A new company's boss gets the title in the owner's language
            // when the template gave the default English one.
            for e in employees.iter_mut().filter(|e| {
                e.role_kind == RoleKind::Ceo && e.title == DEFAULT_BOSS_TITLE && title != e.title
            }) {
                *e = self
                    .org
                    .update_employee(
                        e.id,
                        EmployeePatch {
                            title: Some(title.clone()),
                            ..Default::default()
                        },
                    )
                    .await
                    .map_err(|err| {
                        after_create(&made.company.name, "naming the boss's title", err.into())
                    })?;
            }
            return Ok((made.company.id, made.company.name, employees));
        }
        let company = self
            .admin_create_company(
                actor,
                NewCompany {
                    name,
                    mission,
                    ..Default::default()
                },
            )
            .await?;
        let title = boss_title(req);
        let mut ceo = NewEmployee::new(company.id, "CEO", &title, RoleKind::Ceo);
        if let Some(boss) = &req.boss {
            ceo.profile.model_policy.preferred_models = vec![boss.model_id.clone()];
        }
        let ceo = self.admin_hire_employee(actor, ceo).await?;
        Ok((company.id, company.name, vec![ceo]))
    }

    /// The CEO's model and fallback chain, after the company was created.
    async fn boss_on_model(
        &self,
        actor: &Actor,
        name: &str,
        ceo: &Employee,
        boss: &BossChoice,
        req: &CreateCompanyRequest,
    ) -> CoreResult<()> {
        if ceo.profile.model_policy.preferred_models != [boss.model_id.clone()] {
            let mut profile = ceo.profile.clone();
            profile.model_policy.preferred_models = vec![boss.model_id.clone()];
            self.org
                .update_profile(ceo.id, profile)
                .await
                .map_err(|e| after_create(name, "setting the CEO's model", e.into()))?;
        }
        let chain = Chain {
            employee_id: ceo.id,
            ..req.boss_chain.clone()
        };
        let pool = self.connected_pool().await?;
        self.staffing
            .save_chain_accepting(
                actor,
                ceo.id,
                &chain,
                None,
                "set up with the new company",
                &pool,
                req.accept_warnings,
            )
            .await
            .map_err(|e| after_create(name, "saving the boss's fallback chain", staffing_err(e)))?;
        Ok(())
    }

    /// The wizard's "Create company". See the module documentation.
    pub async fn create_company_with_boss(
        &self,
        actor: &Actor,
        req: &CreateCompanyRequest,
    ) -> CoreResult<CreatedCompany> {
        let warnings = self.check_boss_request(actor, req).await?;
        let (company_id, name, hired) = self.create_with_ceo(actor, req).await?;
        let ceo = hired
            .iter()
            .find(|e| e.role_kind == RoleKind::Ceo)
            .cloned()
            .ok_or_else(|| {
                after_create(
                    &name,
                    "finding its CEO",
                    CoreError::not_found("CEO", company_id),
                )
            })?;
        match (&req.boss, &req.boss_app) {
            (Some(boss), _) => self.boss_on_model(actor, &name, &ceo, boss, req).await?,
            (None, app) => self
                .put_boss_on_app(actor, &ceo, app.as_deref())
                .await
                .map_err(|e| after_create(&name, "putting the boss on its coding app", e))?,
        }
        self.staffing
            .set_boss_setup_mode(actor, company_id, req.boss_staffing_mode)
            .await
            .map_err(|e| {
                after_create(&name, "saving how the boss sets up hires", staffing_err(e))
            })?;
        self.record_change(
            actor,
            ChangeRecord::new("staffing.company_with_boss", "company")
                .id(company_id)
                .company(company_id)
                .details(json!({
                    "ceo_id": ceo.id,
                    "boss": req.boss.as_ref().map(|b| json!({ "account_id": b.account_id, "model_id": b.model_id })),
                    "boss_app": req.boss_app,
                    "boss_staffing_mode": req.boss_staffing_mode,
                    // What the owner was warned about and chose anyway.
                    "warnings": warnings
                        .iter()
                        .map(|w| json!({ "model": w.model, "warning": w.message() }))
                        .collect::<Vec<_>>(),
                    "template_id": req.basics.template_id,
                })),
        )
        .await;
        Ok(CreatedCompany {
            company_id,
            name,
            hired: hired.len(),
            ceo_id: ceo.id,
        })
    }
}
