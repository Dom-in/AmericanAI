//! Bringing a retired employee back, as the owner.
//!
//! Retiring leaves a person's permissions, automations and open tasks where
//! they are; only their status holds them back. This is where nothing of that
//! wakes up by itself: standing approvals end, tools come back only when the
//! owner says so, and the employee returns paused (aai-org `bring_back_employee`).

use crate::AppCore;
use aai_automation::WorkflowFilter;
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{CoreError, CoreResult};
use aai_org::{Comeback, ComebackPreview, Employee};
use aai_security::{Action, Actor, AuditEntry, AuditOutcome};
use aai_tasks::TaskFilter;
use serde::Serialize;
use serde_json::json;

const WHY_REVOKED: &str = "the employee had left and was brought back";

/// Everything the owner should know before bringing someone back.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EmployeeComeback {
    #[serde(flatten)]
    pub place: ComebackPreview,
    /// "Always allow" answers of theirs that still count. They end.
    pub standing_approvals: usize,
    /// Unfinished tasks still assigned to them.
    pub open_tasks: usize,
    /// Names of automations that are on and give them work.
    pub automations: Vec<String>,
}

impl AppCore {
    pub async fn employee_comeback(
        &self,
        actor: &Actor,
        id: EmployeeId,
    ) -> CoreResult<EmployeeComeback> {
        self.only_the_owner(actor, id).await?;
        let company = self.org.get_employee(id).await?.company_id;
        let place = self.org.comeback_preview(id).await?;
        let mut tasks = TaskFilter::default().with_assignee(id);
        tasks.company = Some(company);
        let open_tasks = self
            .tasks
            .list_tasks(&tasks)
            .await?
            .iter()
            .filter(|t| !t.status.is_terminal())
            .count();
        Ok(EmployeeComeback {
            place,
            standing_approvals: self
                .grants
                .list(actor, company, Some(id), false)
                .await?
                .len(),
            open_tasks,
            automations: self.automations_naming(company, id).await?,
        })
    }

    /// Bring a retired employee back, paused. Owner only and on record.
    pub async fn admin_bring_back_employee(
        &self,
        actor: &Actor,
        id: EmployeeId,
        how: Comeback,
    ) -> CoreResult<Employee> {
        self.only_the_owner(actor, id).await?;
        let before = self.org.get_employee(id).await?;
        let company = before.company_id;
        let resource = Self::employee_resource(company, Some(id));
        let mut checks = vec![(
            Action::EmployeeHire,
            resource.clone(),
            json!({
                "change": "brought_back",
                "manager_id": how.manager_id,
                "department_id": how.department_id,
                "rights_restored": how.restore_rights == Some(true),
            }),
        )];
        if how.restore_rights == Some(true) {
            checks.push((
                Action::EmployeeGrantPermissions,
                resource,
                json!({
                    "change": "permissions",
                    "tool_permissions": before.profile.tool_permissions,
                    "decision_authority": before.profile.decision_authority,
                }),
            ));
        }
        let back = self
            .audited(actor, &checks, async {
                // Refusals come first, so a refused return changes nothing.
                self.org.check_comeback(id, &how).await?;
                // Then what could act for them, while they still cannot.
                for grant in self.grants.list(actor, company, Some(id), false).await? {
                    self.grants.revoke(actor, grant.id, WHY_REVOKED).await?;
                }
                if how.restore_rights != Some(true) {
                    crate::ext_agents::forget_agent_app(&self.db, id).await?;
                }
                Ok(self.org.bring_back_employee(id, &how, actor).await?)
            })
            .await?;
        self.refresh_running_pauses().await;
        Ok(back)
    }

    async fn only_the_owner(&self, actor: &Actor, id: EmployeeId) -> CoreResult<()> {
        if crate::ext_agents::require_owner(actor).is_ok() {
            return Ok(());
        }
        let why = "only the owner can bring an employee back";
        let company = self.org.get_employee(id).await?.company_id;
        let resource = Self::employee_resource(company, Some(id));
        self.security
            .audit()
            .record(
                AuditEntry::new(actor, Action::EmployeeHire, &resource, AuditOutcome::Denied)
                    .with_reason(why),
            )
            .await?;
        Err(CoreError::PermissionDenied(why.into()))
    }

    /// Enabled automations whose definition names `employee`.
    async fn automations_naming(
        &self,
        company: CompanyId,
        employee: EmployeeId,
    ) -> CoreResult<Vec<String>> {
        let filter = WorkflowFilter {
            company: Some(company),
            ..Default::default()
        };
        let id = employee.to_string();
        let mut names = Vec::new();
        for wf in self.automation.list(&filter).await? {
            let spec =
                serde_json::to_string(&wf.spec).map_err(|e| CoreError::Internal(e.to_string()))?;
            if wf.spec.enabled && spec.contains(&id) {
                names.push(wf.spec.name.clone());
            }
        }
        Ok(names)
    }
}
