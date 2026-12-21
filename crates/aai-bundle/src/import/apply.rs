//! Import, step two: create everything the plan lists, in its safe state.
//!
//! Before anything is written: the actor must be an owner or admin, every
//! required value must be supplied and every included automation and MCP
//! server must build. If a write then fails, everything created so far is
//! removed again; anything that cannot be removed is reported, never hidden.

use super::build::{mcp_transport, new_company, new_employee, workflow_spec};
use crate::error::{BundleError, BundleResult};
use crate::model::{COMPANY_KEY, ScopeDef};
use crate::parse::validate_payload;
use crate::permissions::origin_to_record;
use crate::plan::{ImportPlan, ItemKind, PlannedAction};
use crate::services::BundleServices;
use aai_automation::{WorkflowId, WorkflowSpec};
use aai_core::id::{CompanyId, DepartmentId, EmployeeId};
use aai_mcp::{AccessScope, McpServerId, NewMcpServer, TrustLevel};
use aai_memory::knowledge::DocumentId;
use aai_org::{EmploymentStatus, NewDepartment};
use aai_security::{HumanActor, UserId};
use aai_skills::{Scope, SkillRef};
use serde::Serialize;
use std::collections::HashMap;

/// What an applied import created. Keys are bundle keys.
#[derive(Debug, Clone, Serialize)]
pub struct ImportReport {
    pub company_id: CompanyId,
    pub departments: HashMap<String, DepartmentId>,
    pub employees: HashMap<String, EmployeeId>,
    pub automations: HashMap<String, WorkflowId>,
    pub mcp_servers: HashMap<String, McpServerId>,
    pub documents: HashMap<String, DocumentId>,
    /// Skill assignments made, all switched off.
    pub skills_assigned: usize,
    /// Items not imported, with the reason.
    pub skipped: Vec<String>,
    pub applied_by: UserId,
}

/// Records written so far, for undo.
#[derive(Default)]
struct Created {
    company: Option<CompanyId>,
    skills: Vec<(SkillRef, Scope)>,
    workflows: Vec<WorkflowId>,
    servers: Vec<McpServerId>,
}

impl BundleServices {
    /// Apply a plan on behalf of a verified human owner or admin.
    pub async fn apply(&self, plan: &ImportPlan, actor: &HumanActor) -> BundleResult<ImportReport> {
        if !actor.role().is_installation_wide() {
            return Err(BundleError::Forbidden(format!(
                "importing a company needs an owner or admin; this session is a {}",
                actor.role()
            )));
        }
        validate_payload(&plan.bundle.payload, &self.limits)?;
        let missing = plan.missing_inputs();
        if !missing.is_empty() {
            return Err(BundleError::NotApplicable(format!(
                "values are still needed for: {}",
                missing.join(", ")
            )));
        }
        let limited = |e| origin_to_record(e, |id| plan.accepted(id)).is_some();
        if self.origins.is_none() && plan.bundle.payload.employees.iter().any(limited) {
            return Err(BundleError::NotApplicable(
                "an employee's network limit cannot be recorded here, so nothing was imported"
                    .into(),
            ));
        }
        let mut created = Created::default();
        match self.write(plan, actor, &mut created).await {
            Ok(report) => Ok(report),
            Err(cause) => {
                let failures = self.undo(created).await;
                if failures.is_empty() {
                    Err(cause)
                } else {
                    Err(BundleError::PartiallyApplied {
                        cause: cause.to_string(),
                        undo_failures: failures,
                    })
                }
            }
        }
    }

    async fn write(
        &self,
        plan: &ImportPlan,
        actor: &HumanActor,
        created: &mut Created,
    ) -> BundleResult<ImportReport> {
        let p = &plan.bundle.payload;
        let company = self
            .org
            .create_company(new_company(plan, &p.company))
            .await?;
        created.company = Some(company.id);

        let mut departments: HashMap<String, DepartmentId> = HashMap::new();
        let mut pending: Vec<_> = p.departments.iter().collect();
        while !pending.is_empty() {
            let before = pending.len();
            let mut rest = Vec::new();
            for d in pending {
                let parent = match &d.parent {
                    None => None,
                    Some(k) => match departments.get(k) {
                        Some(id) => Some(*id),
                        None => {
                            rest.push(d);
                            continue;
                        }
                    },
                };
                let mut input = NewDepartment::new(company.id, d.name.clone());
                input.parent_id = parent;
                input.description = d.description.clone();
                let dep = self.org.create_department(input).await?;
                departments.insert(d.key.clone(), dep.id);
            }
            if rest.len() == before {
                return Err(BundleError::rejected(
                    "department parents cannot be resolved",
                ));
            }
            pending = rest;
        }

        let mut employees: HashMap<String, EmployeeId> = HashMap::new();
        let mut pending: Vec<_> = p.employees.iter().collect();
        while !pending.is_empty() {
            let before = pending.len();
            let mut rest = Vec::new();
            for e in pending {
                let manager = match &e.manager {
                    None => None,
                    Some(k) => match employees.get(k) {
                        Some(id) => Some(*id),
                        None => {
                            rest.push(e);
                            continue;
                        }
                    },
                };
                let hired = self
                    .org
                    .hire_employee(new_employee(plan, company.id, e, &departments, manager))
                    .await?;
                // Before anything else: the limit is there before the
                // employee can ever be given work.
                if let (Some(origin), Some(origins)) =
                    (origin_to_record(e, |id| plan.accepted(id)), &self.origins)
                {
                    origins.record_origin(hired.id, origin).await?;
                }
                self.org
                    .change_status(hired.id, EmploymentStatus::Offline)
                    .await?;
                employees.insert(e.key.clone(), hired.id);
            }
            if rest.len() == before {
                return Err(BundleError::rejected("reporting lines cannot be resolved"));
            }
            pending = rest;
        }
        for d in &p.departments {
            if let (Some(head), Some(dep)) = (&d.head, departments.get(&d.key)) {
                let head = employees.get(head).copied();
                self.org.set_department_head(*dep, head).await?;
            }
        }

        let mut refs: HashMap<String, String> = HashMap::new();
        refs.insert(COMPANY_KEY.into(), company.id.to_string());
        refs.extend(departments.iter().map(|(k, v)| (k.clone(), v.to_string())));
        refs.extend(employees.iter().map(|(k, v)| (k.clone(), v.to_string())));

        let mut skipped = Vec::new();
        for item in &plan.items {
            if let PlannedAction::Skip(reason) = &item.action {
                skipped.push(format!("{}: {reason}", item.label));
            }
        }
        let skills_assigned = self.write_skills(plan, &refs, created).await?;
        let automations = self
            .write_automations(plan, &refs, company.id, created)
            .await?;
        let mcp_servers = self
            .write_mcp(plan, company.id, &employees, created)
            .await?;
        // Undone with the company, which they belong to.
        let documents = self
            .write_documents(plan, actor, company.id, &departments, &employees)
            .await?;

        Ok(ImportReport {
            company_id: company.id,
            departments,
            employees,
            automations,
            mcp_servers,
            documents,
            skills_assigned,
            skipped,
            applied_by: actor.user_id(),
        })
    }

    async fn write_skills(
        &self,
        plan: &ImportPlan,
        refs: &HashMap<String, String>,
        created: &mut Created,
    ) -> BundleResult<usize> {
        let Some(skills) = &self.skills else {
            return Ok(0);
        };
        let assignable: Vec<&str> = plan
            .items
            .iter()
            .filter(|i| i.kind == ItemKind::Skill && i.action == PlannedAction::AssignInactive)
            .map(|i| i.key.as_str())
            .collect();
        let mut n = 0;
        for s in &plan.bundle.payload.skills {
            let (scope, scope_key) = match &s.scope {
                ScopeDef::Company => (Scope::Company(refs[COMPANY_KEY].clone()), COMPANY_KEY),
                ScopeDef::Department(k) => (Scope::Department(lookup(refs, k)?), k.as_str()),
                ScopeDef::Employee(k) => (Scope::Employee(lookup(refs, k)?), k.as_str()),
            };
            let item_key = format!("{}/{}@{scope_key}", s.package_id, s.skill);
            if !assignable.contains(&item_key.as_str()) {
                continue;
            }
            let skill = SkillRef::new(s.package_id.clone(), s.skill.clone());
            skills.assign(&skill, &scope, false).await?;
            created.skills.push((skill, scope));
            n += 1;
        }
        Ok(n)
    }

    async fn write_automations(
        &self,
        plan: &ImportPlan,
        refs: &HashMap<String, String>,
        company: CompanyId,
        created: &mut Created,
    ) -> BundleResult<HashMap<String, WorkflowId>> {
        let mut out = HashMap::new();
        let Some(automation) = &self.automation else {
            return Ok(out);
        };
        let mut specs: Vec<(String, WorkflowSpec)> = Vec::new();
        for a in &plan.bundle.payload.automations {
            if plan.is_excluded(&a.key) || skipped(plan, &a.key) {
                continue;
            }
            let spec = workflow_spec(plan, &a.spec, refs, company).map_err(|e| {
                BundleError::NotApplicable(format!("automation \"{}\": {e}", a.name))
            })?;
            specs.push((a.key.clone(), spec));
        }
        for (key, spec) in specs {
            let name = spec.name.clone();
            let wf = automation.create(spec).await.map_err(|e| {
                BundleError::NotApplicable(format!("automation \"{name}\" was refused: {e}"))
            })?;
            created.workflows.push(wf.id);
            out.insert(key, wf.id);
        }
        Ok(out)
    }

    async fn write_mcp(
        &self,
        plan: &ImportPlan,
        company: CompanyId,
        employees: &HashMap<String, EmployeeId>,
        created: &mut Created,
    ) -> BundleResult<HashMap<String, McpServerId>> {
        let mut out = HashMap::new();
        let Some(mcp) = &self.mcp else {
            return Ok(out);
        };
        for m in &plan.bundle.payload.mcp_servers {
            if plan.is_excluded(&m.key) || skipped(plan, &m.key) {
                continue;
            }
            let transport = mcp_transport(plan, &m.transport).map_err(|e| {
                BundleError::NotApplicable(format!("MCP server \"{}\": {e}", m.name))
            })?;
            let scope = if m.employees.is_empty() {
                AccessScope::company(company.to_string())
            } else {
                AccessScope {
                    employees: m
                        .employees
                        .iter()
                        .filter_map(|k| employees.get(k).map(ToString::to_string))
                        .collect(),
                    ..AccessScope::nobody()
                }
            };
            let mut new = NewMcpServer::new(m.name.clone(), transport, scope);
            new.enabled = false;
            new.trust = TrustLevel::Untrusted;
            let server = mcp.add_server(new).await?;
            created.servers.push(server.id);
            out.insert(m.key.clone(), server.id);
        }
        Ok(out)
    }

    /// Remove what a failed import created. Returns what could not be removed.
    async fn undo(&self, created: Created) -> Vec<String> {
        let mut failures = Vec::new();
        if let Some(mcp) = &self.mcp {
            for id in created.servers {
                if let Err(e) = mcp.remove_server(id).await {
                    failures.push(format!("MCP server {id}: {e}"));
                }
            }
        }
        if let Some(automation) = &self.automation {
            for id in created.workflows {
                if let Err(e) = automation.delete(id).await {
                    failures.push(format!("automation {id}: {e}"));
                }
            }
        }
        if let Some(skills) = &self.skills {
            for (skill, scope) in created.skills {
                if let Err(e) = skills.unassign(&skill, &scope).await {
                    failures.push(format!("skill assignment {skill}: {e}"));
                }
            }
        }
        if let Some(id) = created.company
            && let Err(e) = self.org.delete_company(id).await
        {
            failures.push(format!("company {id}: {e}"));
        }
        failures
    }
}

fn lookup(refs: &HashMap<String, String>, key: &str) -> BundleResult<String> {
    refs.get(key)
        .cloned()
        .ok_or_else(|| BundleError::rejected(format!("unknown reference {key:?}")))
}

pub(super) fn skipped(plan: &ImportPlan, key: &str) -> bool {
    plan.items
        .iter()
        .any(|i| i.key == key && matches!(i.action, PlannedAction::Skip(_)))
}
