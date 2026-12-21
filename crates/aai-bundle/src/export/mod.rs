//! Export: read a company through the subsystems' APIs and build a bundle.
//!
//! What is exported: company profile and policy, departments, employees
//! (definition only), skill assignments (references), automations
//! (definitions, scrubbed) and MCP server definitions (command or URL, with
//! every secret, header value, environment value and local path turned into
//! a placeholder), and the Knowledge Base documents the person may see.
//!
//! What is never exported, because it is never read: what employees remember, lessons,
//! transcripts, task history, audit records, account ids and keys, secret
//! values or references, Bridge devices, employee status and timestamps.

mod automation;
mod documents;
mod employee;
mod extras;
mod private_text;

pub use documents::ExportedDocuments;
pub use employee::{EmployeeTemplate, FoundPiece, KnownNames, Place};
pub use private_text::{Piece, PieceKind};

use crate::error::BundleResult;
use crate::integrity::integrity_for;
use crate::model::{
    BUNDLE_FORMAT, BUNDLE_SCHEMA_VERSION, Bundle, CompanyDef, DepartmentDef, EmployeeDef,
    ModelHintsDef, Payload, PolicyDef, ProficiencyDef,
};
use crate::parse::validate_payload;
use crate::scrub::{PlaceholderSet, clean_text};
use crate::services::BundleServices;
use aai_core::id::CompanyId;
use aai_memory::knowledge::Shown;
use aai_org::{Company, Department, Employee};
use std::collections::HashMap;

/// A finished export.
#[derive(Debug, Clone)]
pub struct ExportOutcome {
    pub bundle: Bundle,
    /// What was removed or left out, for the owner to read before sharing.
    pub notes: Vec<String>,
    pub documents: ExportedDocuments,
}

/// Source ids (as strings) to bundle keys.
#[derive(Debug, Default)]
pub(crate) struct KeyMap {
    pub departments: HashMap<String, String>,
    pub employees: HashMap<String, String>,
    pub company_id: String,
}

impl KeyMap {
    /// The bundle key for a source id of the company, a department or an employee.
    pub fn key_of(&self, id: &str) -> Option<&str> {
        if id == self.company_id {
            return Some(crate::model::COMPANY_KEY);
        }
        self.departments
            .get(id)
            .or_else(|| self.employees.get(id))
            .map(String::as_str)
    }
}

pub(crate) struct Ctx {
    pub keys: KeyMap,
    pub placeholders: PlaceholderSet,
    pub notes: Vec<String>,
}

impl Ctx {
    /// Clean free text, noting what was removed and where.
    pub fn text(&mut self, what: &str, text: &str) -> String {
        let (clean, changed) = clean_text(text);
        if changed {
            self.notes.push(format!(
                "{what}: a secret or local path was removed from the text"
            ));
        }
        clean
    }
}

impl BundleServices {
    /// Export one company. The bundle carries an integrity digest and is
    /// checked against this installation's own import limits before it is
    /// returned, so an export that could not be imported fails here.
    ///
    /// Of the Knowledge Base it holds only the documents that are for the
    /// whole company; see [`export_company_shown`](Self::export_company_shown).
    pub async fn export_company(&self, id: CompanyId) -> BundleResult<ExportOutcome> {
        self.export_company_shown(id, Shown::WholeCompanyOnly).await
    }

    /// [`export_company`](Self::export_company) for a person who may open
    /// the documents `shown` says.
    pub async fn export_company_shown(
        &self,
        id: CompanyId,
        shown: Shown,
    ) -> BundleResult<ExportOutcome> {
        let company = self.org.get_company(id).await?;
        let departments = self.org.list_departments(id).await?;
        let employees = self.org.list_employees(id, false).await?;

        let mut ctx = Ctx {
            keys: KeyMap {
                company_id: id.to_string(),
                ..KeyMap::default()
            },
            placeholders: PlaceholderSet::default(),
            notes: Vec::new(),
        };
        for (i, d) in departments.iter().enumerate() {
            ctx.keys
                .departments
                .insert(d.id.to_string(), format!("d{}", i + 1));
        }
        for (i, e) in employees.iter().enumerate() {
            ctx.keys
                .employees
                .insert(e.id.to_string(), format!("e{}", i + 1));
        }

        let company_def = company_def(&mut ctx, &company);
        let department_defs = departments
            .iter()
            .map(|d| department_def(&mut ctx, d))
            .collect();
        let mut employee_defs = Vec::with_capacity(employees.len());
        for e in &employees {
            let mut def = employee_def(&mut ctx, e);
            def.origin = match &self.origins {
                Some(origins) => origins.origin_of(e.id).await?,
                None => None,
            };
            if def.origin.is_none() {
                ctx.notes.push(format!(
                    "employee {}: it is not known whether they came from a package; an import \
                     keeps them off the network unless that is accepted",
                    def.key
                ));
            }
            employee_defs.push(def);
        }
        let skills = self.export_skills(&mut ctx).await?;
        let automations = self.export_automations(&mut ctx, id).await?;
        let mcp_servers = self.export_mcp(&mut ctx).await?;

        let (document_defs, documents) = self.export_documents(&mut ctx, id, shown).await?;

        let payload = Payload {
            company: company_def,
            departments: department_defs,
            employees: employee_defs,
            skills,
            automations,
            mcp_servers,
            documents: document_defs,
            placeholders: ctx.placeholders.into_vec(),
        };
        validate_payload(&payload, &self.limits)?;
        let bundle = Bundle {
            format: BUNDLE_FORMAT.to_string(),
            schema_version: BUNDLE_SCHEMA_VERSION,
            exported_at: aai_core::now(),
            generator: format!("AmericanAI aai-bundle {}", env!("CARGO_PKG_VERSION")),
            integrity: Some(integrity_for(&payload)?),
            payload,
        };
        Ok(ExportOutcome {
            bundle,
            notes: ctx.notes,
            documents,
        })
    }
}

fn company_def(ctx: &mut Ctx, c: &Company) -> CompanyDef {
    CompanyDef {
        name: ctx.text("company name", &c.name),
        description: ctx.text("company description", &c.description),
        mission: ctx.text("company mission", &c.mission),
        monthly_budget_usd: c.monthly_budget_usd,
        policy: PolicyDef {
            max_employees: c.policy.max_employees,
            max_employees_per_department: c.policy.max_employees_per_department,
            recruitment_requires_approval: c.policy.recruitment_requires_approval,
            max_concurrent_working: c.policy.max_concurrent_working,
            allowed_tools: c.policy.allowed_tools.clone(),
            approval_policy: c.policy.approval_policy,
        },
    }
}

fn department_def(ctx: &mut Ctx, d: &Department) -> DepartmentDef {
    let key = ctx.keys.departments[&d.id.to_string()].clone();
    let head = d
        .head_id
        .and_then(|h| ctx.keys.employees.get(&h.to_string()).cloned());
    if d.head_id.is_some() && head.is_none() {
        ctx.notes.push(format!(
            "department \"{}\": its head is retired and was not exported",
            d.name
        ));
    }
    DepartmentDef {
        parent: d
            .parent_id
            .and_then(|p| ctx.keys.departments.get(&p.to_string()).cloned()),
        name: ctx.text(&format!("department {key} name"), &d.name),
        description: ctx.text(&format!("department {key} description"), &d.description),
        head,
        key,
    }
}

fn employee_def(ctx: &mut Ctx, e: &Employee) -> EmployeeDef {
    let key = ctx.keys.employees[&e.id.to_string()].clone();
    let manager = e
        .manager_id
        .and_then(|m| ctx.keys.employees.get(&m.to_string()).cloned());
    if e.manager_id.is_some() && manager.is_none() {
        ctx.notes.push(format!(
            "employee {key}: their manager is retired and was not exported"
        ));
    }
    let p = &e.profile;
    let what = format!("employee {key}");
    let mut preferred_models = Vec::new();
    for m in &p.model_policy.preferred_models {
        if contains_uuid(m) || crate::scrub::looks_secret(m) {
            ctx.notes.push(format!(
                "{what}: a preferred model entry that looked like an account id was left out"
            ));
        } else {
            preferred_models.push(m.clone());
        }
    }
    EmployeeDef {
        department: e
            .department_id
            .and_then(|d| ctx.keys.departments.get(&d.to_string()).cloned()),
        manager,
        name: ctx.text(&what, &e.name),
        title: ctx.text(&what, &e.title),
        role_kind: e.role_kind,
        description: ctx.text(&format!("{what} instructions"), &e.description),
        communication_style: ctx.text(&what, &p.personality.communication_style),
        traits: p
            .personality
            .traits
            .iter()
            .map(|t| ctx.text(&what, t))
            .collect(),
        proficiencies: p
            .skills
            .iter()
            .map(|s| ProficiencyDef {
                name: s.name.clone(),
                level: s.level,
            })
            .collect(),
        responsibilities: p
            .responsibilities
            .iter()
            .map(|r| ctx.text(&format!("{what} responsibilities"), r))
            .collect(),
        tool_permissions: p.tool_permissions.clone(),
        decision_authority: p.decision_authority,
        approval_policy: p.approval_policy,
        dotted_line_departments: p
            .dotted_line_departments
            .iter()
            .filter_map(|d| ctx.keys.departments.get(&d.to_string()).cloned())
            .collect(),
        model_hints: ModelHintsDef {
            preferred_tier: p.model_policy.preferred_tier,
            requires_tools: p.model_policy.requires_tools,
            requires_vision: p.model_policy.requires_vision,
            requires_long_context: p.model_policy.requires_long_context,
            preferred_models,
            max_cost_per_task_usd: p.model_policy.max_cost_per_task_usd,
            allow_local_only: p.model_policy.allow_local_only,
        },
        origin: None,
        key,
    }
}

/// True when any `/`, `:` or whitespace separated part of `s` is a UUID.
pub(crate) fn contains_uuid(s: &str) -> bool {
    s.split(|c: char| c == '/' || c == ':' || c.is_whitespace())
        .any(|part| uuid::Uuid::parse_str(part).is_ok())
}
