//! [`LaunchGate`] over the app's own state: the emergency-stop flag, company
//! and employee pauses, the employee's permission set and the company's
//! approval policy. Nothing here is decided by a model.

use aai_core::ApprovalPolicy;
use aai_core::id::{CompanyId, EmployeeId};
use aai_extagent::{ExtAgentError, ExtResult, LaunchGate};
use aai_org::{OrgService, PauseScope};
use aai_storage::Db;
use async_trait::async_trait;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The settings key `team.rs` writes when the owner stops a company's work.
/// Kept in step with `team::paused_key` (a test in `tests/ext_agents.rs`
/// stops a company through the team API and checks the gate sees it).
fn company_work_paused_key(company: CompanyId) -> String {
    format!("company_work_paused.{company}")
}

/// The owner's "trusted repository" mark for CLIs that load repository
/// configuration. Kept in the app settings until aai-git's connected
/// repositories carry such a flag; set only through
/// `AppCore::ext_agent_set_repo_trusted` (a person, audited).
pub(crate) fn repo_trusted_key(company: CompanyId, repository: &str) -> String {
    format!("ext_agent.repo_trusted.{company}.{repository}")
}

fn org_err(e: aai_org::OrgError) -> ExtAgentError {
    match aai_core::CoreError::from(e) {
        aai_core::CoreError::NotFound { entity, id } => ExtAgentError::NotFound { entity, id },
        other => ExtAgentError::PolicyDenied(format!("could not read the organisation: {other}")),
    }
}

pub(crate) struct AppLaunchGate {
    pub db: Db,
    pub org: OrgService,
    pub emergency_stop: Arc<AtomicBool>,
}

#[async_trait]
impl LaunchGate for AppLaunchGate {
    fn emergency_stopped(&self) -> bool {
        self.emergency_stop.load(Ordering::SeqCst)
    }

    async fn company_paused(&self, company: CompanyId) -> ExtResult<bool> {
        let stopped = self
            .db
            .settings()
            .get::<bool>(&company_work_paused_key(company))
            .await?
            .unwrap_or(false);
        if stopped {
            return Ok(true);
        }
        let pause = self
            .org
            .active_pause(PauseScope::Company(company))
            .await
            .map_err(org_err)?;
        Ok(pause.is_some())
    }

    async fn employee_paused(&self, employee: EmployeeId) -> ExtResult<bool> {
        // Covers the employee's own pause and any department or company pause above it.
        Ok(self
            .org
            .is_paused(employee)
            .await
            .map_err(org_err)?
            .is_some())
    }

    async fn employee_has_permission(&self, employee: EmployeeId, perm: &str) -> ExtResult<bool> {
        // The employee's own permissions limited by the company's allowed
        // tools; none for a retired or suspended employee.
        let tools = self.org.effective_tools(employee).await.map_err(org_err)?;
        Ok(tools.iter().any(|p| p == perm))
    }

    async fn approval_policy(&self, company: CompanyId) -> ExtResult<ApprovalPolicy> {
        Ok(self
            .org
            .get_company(company)
            .await
            .map_err(org_err)?
            .policy
            .approval_policy)
    }

    /// Only a repository the owner marked trusted; unmarked means no.
    async fn repo_trusted(&self, company: CompanyId, repository: &str) -> ExtResult<bool> {
        Ok(self
            .db
            .settings()
            .get::<bool>(&repo_trusted_key(company, repository))
            .await?
            .unwrap_or(false))
    }
}
