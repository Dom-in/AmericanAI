//! Official marketplace skills for the owner: download, add to a company or
//! one employee, see who has them, remove them.
//!
//! An employee gets a skill when it is assigned to them and both the company
//! and the employee hold its grant (see `grants`). "Add to" does these steps
//! together and "Remove" undoes them. Each step is the same authorised and
//! audited call as doing it by hand, so only a person can make them.

use super::skill_fetch::SkillSourceFetcher;
use super::skills::{AssignScope, skill_permission};
use crate::{AppCore, Readable};
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{CoreError, CoreResult};
use aai_org::Employee;
use aai_security::{Actor, Resource};
use aai_skills::{Fetcher, OFFICIAL_SKILL_PREFIX, Review, Scope, ScopeSet};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// Where the owner adds a skill.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum SkillTarget {
    /// Everybody who works there now.
    Company(CompanyId),
    Employee(EmployeeId),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkillHolder {
    pub id: EmployeeId,
    pub name: String,
}

/// Who has a skill in one company.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkillPlacement {
    pub company_id: CompanyId,
    pub company_name: String,
    /// Added to the whole company (people hired later still need it added).
    pub whole_company: bool,
    /// Employees who get it in their work.
    pub employees: Vec<SkillHolder>,
    /// How many people work there.
    pub total_employees: usize,
}

/// The grant names that cover a skill: with and without its package.
pub(super) fn grant_names(package_id: &str, name: &str) -> [String; 2] {
    [skill_permission(package_id, name), format!("skill.{name}")]
}

impl AppCore {
    /// Download an official skill over the network and put it in review.
    pub async fn skill_official_download(&self, actor: &Actor, skill: &str) -> CoreResult<Review> {
        let fetcher = SkillSourceFetcher::for_official(self.skills.limits().clone())?;
        self.skill_official_stage(actor, skill, &fetcher).await
    }

    /// [`Self::skill_official_download`] with a given way to get the files.
    pub async fn skill_official_stage(
        &self,
        actor: &Actor,
        skill: &str,
        fetcher: &dyn Fetcher,
    ) -> CoreResult<Review> {
        let entry = self
            .skills
            .official_index()
            .get(skill)
            .ok_or_else(|| CoreError::NotFound {
                entity: "official skill",
                id: skill.to_string(),
            })?;
        let resource = Resource::Package {
            name: entry.package_id(),
        };
        self.authorise_skills(
            actor,
            &resource,
            "stage",
            json!({ "version": entry.version, "commit": entry.commit, "content_hash": entry.sha256 }),
        )
        .await?;
        let staged = self
            .skills
            .stage_official(skill, fetcher)
            .await
            .map_err(CoreError::from);
        self.audit_skill_failure(actor, &resource, "stage", &staged)
            .await;
        let v = staged?;
        self.skill_review(&v.package_id, &v.version).await
    }

    /// Give an installed skill to everybody in a company, or to one employee.
    /// Safe to repeat, for example after hiring more people.
    pub async fn skill_add_to(
        &self,
        actor: &Actor,
        package_id: &str,
        name: &str,
        target: SkillTarget,
    ) -> CoreResult<Vec<SkillPlacement>> {
        let (company, employees, scope) = match target {
            SkillTarget::Company(c) => (c, self.staff_of(c).await?, AssignScope::Company(c)),
            SkillTarget::Employee(e) => {
                let employee = self.org.get_employee(e).await?;
                (
                    employee.company_id,
                    vec![employee],
                    AssignScope::Employee(e),
                )
            }
        };
        // Before the first step, so a refusal changes nothing.
        self.reading(actor, Readable::Company(company)).await?;
        if let Some(gone) = employees.iter().find(|e| !e.is_employed()) {
            return Err(CoreError::Invalid(format!(
                "{} no longer works here",
                gone.name
            )));
        }
        let grant = skill_permission(package_id, name);
        self.skill_assign(actor, package_id, name, scope, true)
            .await?;
        let allowed = self.org.get_company(company).await?.policy.allowed_tools;
        if !allowed.contains(&grant) {
            self.extension_grant_set(actor, company, None, &grant, true)
                .await?;
        }
        for e in employees {
            if !e.profile.tool_permissions.contains(&grant) {
                self.extension_grant_set(actor, company, Some(e.id), &grant, true)
                    .await?;
            }
        }
        self.skill_placements(actor, package_id, name).await
    }

    /// Take a skill away from a whole company or from one employee.
    pub async fn skill_remove_from(
        &self,
        actor: &Actor,
        package_id: &str,
        name: &str,
        target: SkillTarget,
    ) -> CoreResult<Vec<SkillPlacement>> {
        let (company, employees) = match target {
            SkillTarget::Company(c) => (c, self.org.list_employees(c, true).await?),
            SkillTarget::Employee(e) => {
                let employee = self.org.get_employee(e).await?;
                (employee.company_id, vec![employee])
            }
        };
        self.reading(actor, Readable::Company(company)).await?;
        let scopes: Vec<Scope> = self
            .skills
            .assignments(Some(package_id))
            .await?
            .into_iter()
            .filter(|a| a.skill.name == name)
            .map(|a| a.scope)
            .collect();
        for e in employees {
            for grant in grant_names(package_id, name) {
                if e.profile.tool_permissions.contains(&grant) {
                    self.extension_grant_set(actor, company, Some(e.id), &grant, false)
                        .await?;
                }
            }
            if scopes.contains(&Scope::Employee(e.id.to_string())) {
                self.skill_unassign(actor, package_id, name, AssignScope::Employee(e.id))
                    .await?;
            }
        }
        if let SkillTarget::Company(c) = target {
            let allowed = self.org.get_company(c).await?.policy.allowed_tools;
            for grant in grant_names(package_id, name) {
                if allowed.contains(&grant) {
                    self.extension_grant_set(actor, c, None, &grant, false)
                        .await?;
                }
            }
            if scopes.contains(&Scope::Company(c.to_string())) {
                self.skill_unassign(actor, package_id, name, AssignScope::Company(c))
                    .await?;
            }
        }
        self.skill_placements(actor, package_id, name).await
    }

    /// Who has a skill, among the companies `actor` may view: every one with
    /// somebody who gets it in their work, or that it was added to. Empty when
    /// it is not installed.
    pub async fn skill_placements(
        &self,
        actor: &Actor,
        package_id: &str,
        name: &str,
    ) -> CoreResult<Vec<SkillPlacement>> {
        let assignments = self.skills.assignments(Some(package_id)).await?;
        let grants = grant_names(package_id, name);
        let mut out = Vec::new();
        for company in self.companies_for(actor).await? {
            let staff = self.staff_of(company.id).await?;
            let mut employees = Vec::new();
            for e in &staff {
                let tools = self.org.effective_tools(e.id).await?;
                if !tools.iter().any(|t| grants.contains(t)) {
                    continue;
                }
                let scope = self.skill_scope_of(e).await?;
                let gets =
                    self.skills.effective_skills(&scope).await?.iter().any(|s| {
                        s.info.skill.package_id == package_id && s.info.skill.name == name
                    });
                if gets {
                    employees.push(SkillHolder {
                        id: e.id,
                        name: e.name.clone(),
                    });
                }
            }
            let whole_company = assignments.iter().any(|a| {
                a.skill.name == name
                    && a.enabled
                    && a.scope == Scope::Company(company.id.to_string())
            });
            if whole_company || !employees.is_empty() {
                out.push(SkillPlacement {
                    company_id: company.id,
                    company_name: company.name,
                    whole_company,
                    employees,
                    total_employees: staff.len(),
                });
            }
        }
        Ok(out)
    }

    /// Remove a downloaded official skill: take it away from everybody, then
    /// delete its files. It can be downloaded again.
    pub async fn skill_official_remove(&self, actor: &Actor, skill: &str) -> CoreResult<()> {
        let package_id = aai_skills::official_package_id(skill);
        // Nothing is taken away before the caller may remove the package and
        // reach every company that could have it.
        self.reading(actor, Readable::EveryCompany).await?;
        self.authorise_skills(
            actor,
            &Resource::Package {
                name: package_id.clone(),
            },
            "remove",
            json!({ "skill": skill }),
        )
        .await?;
        for company in self.org.list_companies().await? {
            self.skill_remove_from(actor, &package_id, skill, SkillTarget::Company(company.id))
                .await?;
        }
        self.skill_uninstall(actor, &package_id).await
    }

    /// Whether an official skill is downloaded and approved.
    pub(crate) async fn official_skill_installed(&self, skill: &str) -> CoreResult<bool> {
        let id = format!("{OFFICIAL_SKILL_PREFIX}{skill}");
        Ok(self
            .skills
            .list_packages()
            .await?
            .iter()
            .any(|p| p.id == id && p.active_version.is_some()))
    }

    async fn staff_of(&self, company: CompanyId) -> CoreResult<Vec<Employee>> {
        let mut staff = self.org.list_employees(company, false).await?;
        staff.retain(Employee::is_employed);
        Ok(staff)
    }

    /// The scopes that apply to an employee: themselves, their department and
    /// the departments above it, and the company.
    async fn skill_scope_of(&self, e: &Employee) -> CoreResult<ScopeSet> {
        let mut departments: Vec<String> = Vec::new();
        let mut next = e.department_id;
        while let Some(id) = next {
            if departments.contains(&id.to_string()) {
                break;
            }
            departments.push(id.to_string());
            next = self.org.get_department(id).await?.parent_id;
        }
        Ok(ScopeSet::for_employee(
            e.company_id.to_string(),
            departments,
            e.id.to_string(),
        ))
    }
}
