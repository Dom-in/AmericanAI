//! Projects: list with progress, detail, create, edit, status and milestones, as the owner.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::{Change, Readable};
use aai_app::{NewProjectMilestone, ProjectRow, ProjectView};
use aai_core::id::{CompanyId, ProjectId};
use aai_tasks::{Milestone, NewProject, Project, ProjectPatch, ProjectStatus};
use tauri::State;

#[tauri::command]
pub async fn projects_list(
    state: State<'_, AppState>,
    company_id: CompanyId,
) -> ApiResult<Vec<ProjectRow>> {
    Ok(state
        .reading(Readable::CompanyWork(company_id))
        .await?
        .projects_overview(company_id)
        .await?)
}

/// One project: progress, risks, milestones, recent changes and its tasks.
#[tauri::command]
pub async fn project_get(state: State<'_, AppState>, id: ProjectId) -> ApiResult<ProjectView> {
    Ok(state
        .reading(Readable::Project(id))
        .await?
        .project_view(id)
        .await?)
}

#[tauri::command]
pub async fn project_create(state: State<'_, AppState>, project: NewProject) -> ApiResult<Project> {
    Ok(state
        .changing(Change::NewProject(project.company))
        .await?
        .owner_tasks()
        .create_project(project)
        .await?)
}

#[tauri::command]
pub async fn project_update(
    state: State<'_, AppState>,
    id: ProjectId,
    patch: ProjectPatch,
) -> ApiResult<Project> {
    Ok(state
        .changing(Change::Project(id))
        .await?
        .owner_tasks()
        .update_project(id, patch)
        .await?)
}

/// Change a project's status. The task engine refuses `completed` while work is open.
#[tauri::command]
pub async fn project_set_status(
    state: State<'_, AppState>,
    id: ProjectId,
    status: ProjectStatus,
) -> ApiResult<Project> {
    Ok(state
        .changing(Change::Project(id))
        .await?
        .owner_tasks()
        .set_project_status(id, status)
        .await?)
}

#[tauri::command]
pub async fn project_milestone_create(
    state: State<'_, AppState>,
    project_id: ProjectId,
    milestone: NewProjectMilestone,
) -> ApiResult<Milestone> {
    Ok(state
        .changing(Change::Project(project_id))
        .await?
        .add_project_milestone(project_id, milestone)
        .await?)
}
