//! Company lifecycle.

use super::OrgService;
use crate::error::{OrgError, OrgResult};
use crate::model::{Company, CompanyPatch, NewCompany, required_text, validate_budget};
use crate::repo::{CompanyRepo, EmployeeRepo};
use aai_core::EventKind;
use aai_core::id::CompanyId;
use serde_json::json;

/// Validate the input and build the record. Shared with template instantiation.
pub(crate) fn plan_company(input: NewCompany) -> OrgResult<Company> {
    let now = crate::now();
    Ok(Company {
        id: CompanyId::new(),
        name: required_text("company name", &input.name)?,
        description: input.description.trim().to_string(),
        mission: input.mission.trim().to_string(),
        monthly_budget_usd: validate_budget(input.monthly_budget_usd)?,
        policy: input.policy.sanitized()?,
        created_at: now,
        updated_at: now,
    })
}

impl OrgService {
    /// Create an empty company (no departments, no employees).
    pub async fn create_company(&self, input: NewCompany) -> OrgResult<Company> {
        let company = plan_company(input)?;
        let mut conn = self.conn().await?;
        CompanyRepo::insert(&mut conn, &company).await?;
        drop(conn);
        self.emit(
            EventKind::CompanyCreated,
            format!("Created company \"{}\"", company.name),
            json!({ "company_id": company.id }),
        );
        Ok(company)
    }

    /// Change a company's descriptive fields, budget or policy.
    ///
    /// Tightening the policy never removes existing employees or permissions; it
    /// only constrains what happens from now on (see [`OrgService::effective_tools`]).
    pub async fn update_company(&self, id: CompanyId, patch: CompanyPatch) -> OrgResult<Company> {
        let mut tx = self.begin().await?;
        let mut company = CompanyRepo::get(&mut tx, id)
            .await?
            .ok_or(OrgError::CompanyNotFound(id))?;
        let mut changed: Vec<&str> = Vec::new();
        if let Some(name) = patch.name {
            let name = required_text("company name", &name)?;
            if name != company.name {
                company.name = name;
                changed.push("name");
            }
        }
        if let Some(description) = patch.description {
            let description = description.trim().to_string();
            if description != company.description {
                company.description = description;
                changed.push("description");
            }
        }
        if let Some(mission) = patch.mission {
            let mission = mission.trim().to_string();
            if mission != company.mission {
                company.mission = mission;
                changed.push("mission");
            }
        }
        if let Some(budget) = patch.monthly_budget_usd {
            let budget = validate_budget(budget)?;
            if budget != company.monthly_budget_usd {
                company.monthly_budget_usd = budget;
                changed.push("monthly_budget_usd");
            }
        }
        if let Some(policy) = patch.policy {
            let policy = policy.sanitized()?;
            if policy != company.policy {
                company.policy = policy;
                changed.push("policy");
            }
        }
        if changed.is_empty() {
            return Ok(company);
        }
        company.updated_at = crate::now();
        CompanyRepo::update(&mut tx, &company).await?;
        tx.commit().await?;
        self.emit(
            EventKind::CompanyUpdated,
            format!(
                "Updated company \"{}\" ({})",
                company.name,
                changed.join(", ")
            ),
            json!({ "company_id": company.id, "changed": changed }),
        );
        Ok(company)
    }

    /// Permanently delete a company together with its departments and employees.
    pub async fn delete_company(&self, id: CompanyId) -> OrgResult<()> {
        let mut tx = self.begin().await?;
        let company = CompanyRepo::get(&mut tx, id)
            .await?
            .ok_or(OrgError::CompanyNotFound(id))?;
        let employees = EmployeeRepo::list_by_company(&mut tx, id).await?.len();
        CompanyRepo::delete(&mut tx, id).await?;
        tx.commit().await?;
        self.emit(
            EventKind::CompanyDeleted,
            format!(
                "Deleted company \"{}\" and its {employees} employee records",
                company.name
            ),
            json!({ "company_id": id, "name": company.name, "employees_removed": employees }),
        );
        Ok(())
    }

    pub async fn get_company(&self, id: CompanyId) -> OrgResult<Company> {
        let mut conn = self.conn().await?;
        CompanyRepo::get(&mut conn, id)
            .await?
            .ok_or(OrgError::CompanyNotFound(id))
    }

    /// All companies, oldest first.
    pub async fn list_companies(&self) -> OrgResult<Vec<Company>> {
        let mut conn = self.conn().await?;
        Ok(CompanyRepo::list(&mut conn).await?)
    }
}
