//! The app side of the install flow: who can be asked (aai-org), the task
//! they get (aai-tasks) and the owner's notification (aai-comms). All task
//! and notification text is AmericanAI's own; none comes from a repository.

use aai_comms::{EntityRefs, NewNotification, NotificationKind, NotificationService, Severity};
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use aai_org::{EmploymentStatus, OrgService, RoleKind};
use aai_projectkit::ProjectKitError;
use aai_projectkit::error::KitResult;
use aai_projectkit::install::{
    AssigneeCandidate, AssigneeDirectory, InstallNotifier, InstallRecord, InstallState,
    InstallTaskSink,
};
use aai_tasks::{NewTask, TaskService};
use async_trait::async_trait;

/// The permissions an employee needs to run the install command: winget is
/// not on the command allowlist, so the gatekeeper also asks for
/// `shell.unrestricted`. A pre-approval never stands in for a permission.
const SHELL_RUN: &str = "shell.run";
const SHELL_UNRESTRICTED: &str = "shell.unrestricted";

fn kit_err(e: impl std::fmt::Display) -> ProjectKitError {
    ProjectKitError::Invalid(e.to_string())
}

pub(crate) struct OrgAssignees(pub OrgService);

#[async_trait]
impl AssigneeDirectory for OrgAssignees {
    async fn candidates(&self, company: CompanyId) -> KitResult<Vec<AssigneeCandidate>> {
        let employees = self
            .0
            .list_employees(company, false)
            .await
            .map_err(kit_err)?;
        let mut out = Vec::with_capacity(employees.len());
        for e in employees {
            // What they may use now: their permissions within the company's allowed tools.
            let tools = self.0.effective_tools(e.id).await.map_err(kit_err)?;
            out.push(AssigneeCandidate {
                is_boss: e.role_kind == RoleKind::Ceo && e.manager_id.is_none(),
                active: e.is_employed() && e.status != EmploymentStatus::Suspended,
                can_run_commands: tools.iter().any(|p| p == SHELL_RUN)
                    && tools.iter().any(|p| p == SHELL_UNRESTRICTED),
                employee_id: e.id,
                role_label: e.title,
                name: e.name,
            });
        }
        Ok(out)
    }
}

pub(crate) struct TaskSink(pub TaskService);

#[async_trait]
impl InstallTaskSink for TaskSink {
    async fn create_install_task(
        &self,
        company: CompanyId,
        employee: EmployeeId,
        title: &str,
        body: &str,
    ) -> KitResult<TaskId> {
        let mut new = NewTask::new(company, title);
        new.assignee = Some(employee);
        new.description = body.to_string();
        Ok(self.0.create_task(new).await.map_err(kit_err)?.id)
    }
}

pub(crate) struct Notifier(pub NotificationService);

#[async_trait]
impl InstallNotifier for Notifier {
    async fn install_finished(&self, r: &InstallRecord) -> KitResult<()> {
        let (severity, title, body) = match r.state {
            InstallState::Installed => (
                Severity::Success,
                format!("{} was installed", r.package),
                format!(
                    "{} installed {} (version {}). Request {}.",
                    r.assignee_name,
                    r.package,
                    r.version.as_deref().unwrap_or("not reported"),
                    r.id
                ),
            ),
            _ => (
                Severity::Warning,
                format!("{} was not installed", r.package),
                format!(
                    "{} did not install {}: {}. Request {}.",
                    r.assignee_name,
                    r.package,
                    r.error.as_deref().unwrap_or("no reason was recorded"),
                    r.id
                ),
            ),
        };
        let entities = EntityRefs {
            task: r.task_id,
            employee: Some(r.assigned_employee_id),
            company: Some(r.company_id),
            ..EntityRefs::default()
        };
        self.0
            .notify(
                NewNotification::new(NotificationKind::SystemNotice, severity, title)
                    .body(body)
                    .entities(entities),
            )
            .await
            .map_err(kit_err)?;
        Ok(())
    }
}
