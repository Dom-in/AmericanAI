//! Development workspaces: listing them, their changes, opening the folder
//! and cleaning up. Everything acts as the signed-in person; `AppCore`
//! authorises and audits (`aai_app::dev_workspaces`). Running something in a
//! workspace is `repo_actions`, not here.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::dev_workspaces::{
    CleanupPreview, DevWorkspace, DevWorkspaceDetail, DevWorkspaceId, WorkspaceDiff,
};
use aai_app::repo_actions::RepoActionPin;
use aai_core::id::CompanyId;
use tauri::State;

#[tauri::command]
pub async fn dev_workspaces(
    state: State<'_, AppState>,
    company_id: CompanyId,
) -> ApiResult<Vec<DevWorkspace>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.dev_workspaces(&actor, company_id).await?)
}

#[tauri::command]
pub async fn dev_workspace(
    state: State<'_, AppState>,
    company_id: CompanyId,
    workspace_id: DevWorkspaceId,
) -> ApiResult<DevWorkspaceDetail> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .dev_workspace(&actor, company_id, workspace_id)
        .await?)
}

/// What changed in one file of the workspace's list of changes.
#[tauri::command]
pub async fn dev_workspace_diff(
    state: State<'_, AppState>,
    company_id: CompanyId,
    workspace_id: DevWorkspaceId,
    path: String,
) -> ApiResult<WorkspaceDiff> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .dev_workspace_diff(&actor, company_id, workspace_id, &path)
        .await?)
}

/// Show the workspace's folder in the file manager. The folder comes from
/// the app's own record, never from the window.
#[tauri::command]
pub async fn dev_workspace_open_folder(
    state: State<'_, AppState>,
    company_id: CompanyId,
    workspace_id: DevWorkspaceId,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    let folder = state
        .core
        .dev_workspace_folder(&actor, company_id, workspace_id)
        .await?;
    crate::recovery::commands::show_folder(&folder)
}

/// What cleaning up would delete that is in no commit. Deletes nothing.
#[tauri::command]
pub async fn dev_workspace_cleanup_preview(
    state: State<'_, AppState>,
    company_id: CompanyId,
    workspace_id: DevWorkspaceId,
) -> ApiResult<CleanupPreview> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .dev_workspace_cleanup_preview(&actor, company_id, workspace_id)
        .await?)
}

/// Delete the workspace's folder; `confirmed_files` is the list the person
/// was shown. Refused when the folder no longer matches it.
#[tauri::command]
pub async fn dev_workspace_clean_up(
    state: State<'_, AppState>,
    company_id: CompanyId,
    workspace_id: DevWorkspaceId,
    confirmed_files: Vec<RepoActionPin>,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .dev_workspace_clean_up(&actor, company_id, workspace_id, &confirmed_files)
        .await?)
}
