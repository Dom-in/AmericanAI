//! Projects: a company's bodies of work, each with objectives, milestones and
//! tasks. Thin reads and owner edits over the task engine's project APIs;
//! every number shown is computed by `aai-tasks` from the tasks themselves.

use crate::AppCore;
use aai_core::id::{CompanyId, ProjectId};
use aai_core::{CoreError, CoreResult};
use aai_tasks::{
    Milestone, NewMilestone, Project, ProjectDashboard, ProjectProgress, Task, TaskFilter,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// One project in a company's list, with its progress computed now.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ProjectRow {
    pub project: Project,
    pub progress: ProjectProgress,
}

/// Everything the project page shows: the task engine's dashboard (progress,
/// risks, milestones, recent changes) and the project's tasks.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ProjectView {
    pub dashboard: ProjectDashboard,
    /// Newest change first.
    pub tasks: Vec<Task>,
}

/// A milestone added from a project page. It always belongs to that project.
#[derive(Debug, Clone, Deserialize)]
pub struct NewProjectMilestone {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub due_date: Option<DateTime<Utc>>,
}

impl AppCore {
    /// A company's projects, newest first, each with progress from its tasks.
    pub async fn projects_overview(&self, company: CompanyId) -> CoreResult<Vec<ProjectRow>> {
        self.org.get_company(company).await?;
        let mut rows = Vec::new();
        for project in self.tasks.list_projects(company).await? {
            let progress = self.tasks.project_progress(project.id).await?;
            rows.push(ProjectRow { project, progress });
        }
        rows.sort_by_key(|r| std::cmp::Reverse(r.project.created_at));
        Ok(rows)
    }

    pub async fn project_view(&self, id: ProjectId) -> CoreResult<ProjectView> {
        let dashboard = self.tasks.project_dashboard(id).await?;
        let filter = TaskFilter {
            company: Some(dashboard.project.company),
            project: Some(id),
            ..Default::default()
        };
        let mut tasks = self.tasks.list_tasks(&filter).await?;
        tasks.sort_by_key(|t| std::cmp::Reverse(t.updated_at));
        Ok(ProjectView { dashboard, tasks })
    }

    /// Add a milestone to a project (on the project's company roadmap).
    pub async fn add_project_milestone(
        &self,
        project: ProjectId,
        new: NewProjectMilestone,
    ) -> CoreResult<Milestone> {
        let p = self.tasks.get_project(project).await?;
        if new.name.trim().is_empty() {
            return Err(CoreError::Invalid("a milestone needs a name".into()));
        }
        let mut milestone = NewMilestone::new(p.company, new.name);
        milestone.project = Some(project);
        milestone.description = new.description;
        milestone.due_date = new.due_date;
        Ok(self.owner_tasks().create_milestone(milestone).await?)
    }
}
