//! Building a whole company from a [`CompanyTemplate`].

use super::OrgService;
use super::companies::plan_company;
use super::departments::{create_department_in, set_head_in};
use super::employees::{hire_in, hired_payload, hired_summary};
use crate::error::{OrgError, OrgResult};
use crate::hierarchy::Roster;
use crate::model::{
    Company, CompanyPolicy, Department, Employee, NewCompany, NewDepartment, NewEmployee,
};
use crate::repo::CompanyRepo;
use crate::rules::CompanyContext;
use crate::templates::{self, CompanyTemplate, DepartmentTemplate, RoleTemplate};
use aai_core::EventKind;
use aai_core::id::{DepartmentId, EmployeeId};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// Per-company overrides applied on top of a template.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TemplateOptions {
    /// Company name; defaults to the template's name.
    pub name: Option<String>,
    pub description: Option<String>,
    pub mission: Option<String>,
    pub monthly_budget_usd: Option<f64>,
    /// Company policy; defaults to [`CompanyPolicy::default`]. The template must fit inside it.
    pub policy: Option<CompanyPolicy>,
}

/// Everything that was created from a template.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstantiatedCompany {
    pub company: Company,
    /// In creation order: parents before their sub-departments.
    pub departments: Vec<Department>,
    /// In hiring order: the CEO first, each department head before its members.
    pub employees: Vec<Employee>,
}

fn new_employee(
    ctx: &CompanyContext,
    role: &RoleTemplate,
    index: usize,
    department: Option<DepartmentId>,
    manager: Option<EmployeeId>,
) -> NewEmployee {
    NewEmployee {
        company_id: ctx.company.id,
        department_id: department,
        manager_id: manager,
        name: role
            .name
            .clone()
            .unwrap_or_else(|| templates::persona_name(index)),
        title: role.title.clone(),
        role_kind: role.role_kind,
        description: role.description.clone(),
        profile: role.profile(),
    }
}

impl OrgService {
    /// Create a company from a built-in template (see [`templates::catalog`]).
    pub async fn create_company_from_template(
        &self,
        template_id: &str,
        options: TemplateOptions,
    ) -> OrgResult<InstantiatedCompany> {
        let template = templates::find(template_id)
            .ok_or_else(|| OrgError::TemplateNotFound(template_id.to_string()))?;
        self.instantiate_template(&template, options).await
    }

    /// Create a company from any template, built-in or custom.
    ///
    /// The whole organisation is created in one transaction: the CEO, every
    /// department with its head appointed, and all members, linked
    /// member -> department head -> parent head -> CEO. If anything fails,
    /// nothing is created. Every hire passes the same rules as a manual hire.
    pub async fn instantiate_template(
        &self,
        template: &CompanyTemplate,
        options: TemplateOptions,
    ) -> OrgResult<InstantiatedCompany> {
        let company = plan_company(NewCompany {
            name: options.name.unwrap_or_else(|| template.name.clone()),
            description: options
                .description
                .unwrap_or_else(|| template.description.clone()),
            mission: options.mission.unwrap_or_else(|| template.mission.clone()),
            monthly_budget_usd: options.monthly_budget_usd,
            policy: options.policy.unwrap_or_default(),
        })?;
        template.validate(&company.policy)?;

        let mut tx = self.begin().await?;
        CompanyRepo::insert(&mut tx, &company).await?;
        let mut ctx = CompanyContext {
            company,
            departments: Vec::new(),
            roster: Roster::default(),
        };
        let mut employees: Vec<Employee> = Vec::with_capacity(template.headcount());

        let ceo_input = new_employee(&ctx, &template.ceo, 0, None, None);
        let ceo = hire_in(&mut tx, &mut ctx, ceo_input).await?;
        employees.push(ceo.clone());

        // Depth-first over the department tree: (template, parent department, who the head reports to).
        let mut pending: Vec<(&DepartmentTemplate, Option<DepartmentId>, EmployeeId)> = template
            .departments
            .iter()
            .rev()
            .map(|d| (d, None, ceo.id))
            .collect();
        while let Some((dept_template, parent, reports_to)) = pending.pop() {
            let input = NewDepartment {
                company_id: ctx.company.id,
                parent_id: parent,
                name: dept_template.name.clone(),
                description: dept_template.description.clone(),
            };
            let department = create_department_in(&mut tx, &mut ctx, input).await?;

            let input = new_employee(
                &ctx,
                &dept_template.head,
                employees.len(),
                Some(department.id),
                Some(reports_to),
            );
            let head = hire_in(&mut tx, &mut ctx, input).await?;
            set_head_in(&mut tx, &mut ctx, department.id, Some(head.id)).await?;
            employees.push(head.clone());

            for member in &dept_template.members {
                let input = new_employee(
                    &ctx,
                    member,
                    employees.len(),
                    Some(department.id),
                    Some(head.id),
                );
                employees.push(hire_in(&mut tx, &mut ctx, input).await?);
            }
            pending.extend(
                dept_template
                    .sub_departments
                    .iter()
                    .rev()
                    .map(|s| (s, Some(department.id), head.id)),
            );
        }
        tx.commit().await?;

        self.emit(
            EventKind::CompanyCreated,
            format!(
                "Created company \"{}\" from the \"{}\" template with {} departments and {} employees",
                ctx.company.name,
                template.name,
                ctx.departments.len(),
                employees.len()
            ),
            json!({
                "company_id": ctx.company.id,
                "template_id": template.id,
                "departments": ctx.departments.len(),
                "employees": employees.len(),
            }),
        );
        for d in &ctx.departments {
            self.emit(
                EventKind::DepartmentCreated,
                format!("Created department \"{}\" in \"{}\"", d.name, ctx.company.name),
                json!({ "company_id": d.company_id, "department_id": d.id, "parent_id": d.parent_id, "head_id": d.head_id }),
            );
        }
        for e in &employees {
            self.emit(
                EventKind::EmployeeHired,
                hired_summary(&ctx, e),
                hired_payload(e),
            );
        }
        Ok(InstantiatedCompany {
            company: ctx.company,
            departments: ctx.departments,
            employees,
        })
    }
}
