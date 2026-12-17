//! The organisation as seen by the dispatcher and the task scheduler.

use crate::dispatch::{EmployeeDirectory, WorkerProfile};
use crate::models::AgentModelPolicy;
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{CoreError, CoreResult};
use aai_org::{Employee, EmploymentStatus, OrgError, OrgService};
use aai_tasks::scheduler::{Candidate, WorkforceView};
use async_trait::async_trait;

/// Adapts [`OrgService`] to what the workforce layer needs to know about employees.
#[derive(Clone)]
pub struct OrgStaff {
    org: OrgService,
}

impl OrgStaff {
    pub fn new(org: OrgService) -> Self {
        Self { org }
    }
}

#[async_trait]
impl EmployeeDirectory for OrgStaff {
    async fn profile(&self, employee: EmployeeId) -> CoreResult<Option<WorkerProfile>> {
        let e = match self.org.get_employee(employee).await {
            Ok(e) => e,
            Err(OrgError::EmployeeNotFound(_)) => return Ok(None),
            Err(err) => return Err(err.into()),
        };
        // Tools the employee may use right now: their own permissions within
        // the company's ceiling, and none while suspended or retired.
        let tools = self.org.effective_tools(employee).await.map_err(CoreError::from)?;
        let policy = AgentModelPolicy {
            policy_id: e.profile.model_policy.allow_local_only.then(|| "local_only".to_string()),
            ..Default::default()
        };
        Ok(Some(WorkerProfile {
            employee_id: e.id,
            instructions: instructions(&e),
            model_policy: serde_json::to_value(policy).map_err(|err| CoreError::Internal(err.to_string()))?,
            uses_tools: e.profile.model_policy.requires_tools && !tools.is_empty(),
            name: e.name,
            title: e.title,
        }))
    }
}

#[async_trait]
impl WorkforceView for OrgStaff {
    async fn candidates(&self, company: CompanyId) -> Result<Vec<Candidate>, CoreError> {
        let employees = self.org.list_employees(company, false).await.map_err(CoreError::from)?;
        let mut out = Vec::with_capacity(employees.len());
        for e in employees {
            let tools = self.org.effective_tools(e.id).await.map_err(CoreError::from)?;
            let available = !matches!(
                e.status,
                EmploymentStatus::Suspended | EmploymentStatus::Retired | EmploymentStatus::OnBreak | EmploymentStatus::Offline
            );
            let mut capabilities = Vec::new();
            if e.profile.model_policy.requires_vision {
                capabilities.push("vision".to_string());
            }
            out.push(Candidate {
                employee: e.id,
                department: e.department_id,
                skills: e.profile.skills.iter().map(|s| s.name.clone()).collect(),
                tools,
                capabilities,
                available,
                // One task at a time: an agent run is a single thread of work.
                max_concurrent_tasks: 1,
                external_load: 0,
            });
        }
        Ok(out)
    }
}

/// Role instructions assembled from the employee's stored profile.
fn instructions(e: &Employee) -> String {
    let p = &e.profile;
    let mut s = String::new();
    if !e.description.trim().is_empty() {
        s.push_str(e.description.trim());
        s.push('\n');
    }
    if !p.responsibilities.is_empty() {
        s.push_str("\nResponsibilities:\n");
        for r in &p.responsibilities {
            s.push_str(&format!("- {r}\n"));
        }
    }
    if !p.skills.is_empty() {
        let skills: Vec<String> = p.skills.iter().map(|k| format!("{} (level {}/5)", k.name, k.level)).collect();
        s.push_str(&format!("\nSkills: {}\n", skills.join(", ")));
    }
    if !p.personality.communication_style.trim().is_empty() {
        s.push_str(&format!("\nCommunication style: {}\n", p.personality.communication_style.trim()));
    }
    if !p.personality.traits.is_empty() {
        s.push_str(&format!("Traits: {}\n", p.personality.traits.join(", ")));
    }
    s.trim().to_string()
}
