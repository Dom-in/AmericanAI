use super::{TaskService, required_text};
use crate::error::TaskError;
use crate::model::Project;
use crate::repo::TaskFilter;
use crate::status::{ProjectStatus, TaskStatus};
use aai_core::EventKind;
use aai_core::id::{CompanyId, ProjectId};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// Input for [`TaskService::create_project`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewProject {
    pub company: CompanyId,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub objectives: Vec<String>,
    /// `Planning` (default) or `Active`.
    #[serde(default)]
    pub status: Option<ProjectStatus>,
}

impl NewProject {
    pub fn new(company: CompanyId, name: impl Into<String>) -> Self {
        Self {
            company,
            name: name.into(),
            description: String::new(),
            objectives: Vec::new(),
            status: None,
        }
    }
}

/// Fields to change on a project; `None` leaves a field untouched.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectPatch {
    pub name: Option<String>,
    pub description: Option<String>,
    pub objectives: Option<Vec<String>>,
}

fn clean_objectives(objectives: Vec<String>) -> Result<Vec<String>, TaskError> {
    objectives
        .iter()
        .map(|o| required_text("objective", o))
        .collect()
}

impl TaskService {
    pub async fn create_project(&self, new: NewProject) -> Result<Project, TaskError> {
        let _guard = self.lock().await;
        let status = new.status.unwrap_or(ProjectStatus::Planning);
        if !matches!(status, ProjectStatus::Planning | ProjectStatus::Active) {
            return Err(TaskError::invalid(format!(
                "a new project must start as planning or active, not {status}"
            )));
        }
        self.require_company(new.company).await?;
        let at = self.now();
        let project = Project {
            id: ProjectId::new(),
            company: new.company,
            name: required_text("project name", &new.name)?,
            description: new.description.trim().to_string(),
            objectives: clean_objectives(new.objectives)?,
            status,
            created_at: at,
            updated_at: at,
        };
        self.projects().insert(&project).await?;
        self.publish(
            EventKind::ProjectCreated,
            format!("Created project \"{}\"", project.name),
            json!({"project_id": project.id, "company_id": project.company, "status": project.status}),
        );
        Ok(project)
    }

    /// Edit a project's name, description or objectives.
    pub async fn update_project(
        &self,
        id: ProjectId,
        patch: ProjectPatch,
    ) -> Result<Project, TaskError> {
        let _guard = self.lock().await;
        let mut project = self.require_project(id).await?;
        let mut changed = Vec::new();
        if let Some(name) = patch.name {
            project.name = required_text("project name", &name)?;
            changed.push("name");
        }
        if let Some(description) = patch.description {
            project.description = description.trim().to_string();
            changed.push("description");
        }
        if let Some(objectives) = patch.objectives {
            project.objectives = clean_objectives(objectives)?;
            changed.push("objectives");
        }
        if changed.is_empty() {
            return Ok(project);
        }
        project.updated_at = self.now();
        self.save_project(&project).await?;
        self.publish(
            EventKind::ProjectUpdated,
            format!("Updated project \"{}\" ({})", project.name, changed.join(", ")),
            json!({"project_id": project.id, "company_id": project.company, "change": "project_updated", "fields": changed}),
        );
        Ok(project)
    }

    /// Change a project's status.
    ///
    /// `Completed` is computed, not claimed: it is refused while any task of
    /// the project is neither Completed nor Cancelled, and for a project in
    /// which no task was ever completed.
    pub async fn set_project_status(
        &self,
        id: ProjectId,
        status: ProjectStatus,
    ) -> Result<Project, TaskError> {
        let _guard = self.lock().await;
        let mut project = self.require_project(id).await?;
        let from = project.status;
        if from == status {
            return Ok(project);
        }
        if !from.can_transition_to(status) {
            return Err(TaskError::InvalidProjectTransition { from, to: status });
        }
        if status == ProjectStatus::Completed {
            let tasks = self.tasks().list(&TaskFilter::project(id)).await?;
            let open = tasks.iter().filter(|t| !t.status.is_terminal()).count();
            if open > 0 {
                return Err(TaskError::Conflict(format!(
                    "project \"{}\" cannot be completed: {open} of its {} task(s) are neither completed nor cancelled",
                    project.name,
                    tasks.len()
                )));
            }
            if !tasks.iter().any(|t| t.status == TaskStatus::Completed) {
                return Err(TaskError::Conflict(format!(
                    "project \"{}\" cannot be completed: it has no completed tasks",
                    project.name
                )));
            }
        }
        project.status = status;
        project.updated_at = self.now();
        self.save_project(&project).await?;
        self.publish(
            EventKind::ProjectUpdated,
            format!("Project \"{}\" moved from {from} to {status}", project.name),
            json!({"project_id": project.id, "company_id": project.company, "change": "status", "from": from, "to": status}),
        );
        Ok(project)
    }

    pub async fn get_project(&self, id: ProjectId) -> Result<Project, TaskError> {
        self.require_project(id).await
    }

    /// A company's projects, oldest first.
    pub async fn list_projects(&self, company: CompanyId) -> Result<Vec<Project>, TaskError> {
        Ok(self.projects().list_by_company(company).await?)
    }

    async fn save_project(&self, project: &Project) -> Result<(), TaskError> {
        if self.projects().update(project).await? {
            Ok(())
        } else {
            Err(TaskError::not_found("project", project.id))
        }
    }
}
