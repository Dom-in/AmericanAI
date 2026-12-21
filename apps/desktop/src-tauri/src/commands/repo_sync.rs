//! Keeping agent branches up to date with a repository (aai-reposync), and
//! the owner-approval queue repository sync files pushes and cleanups into.
//! Each command calls `aai_app::repos`; owner actions take the signed-in
//! session's actor (never one sent by the webview) and are audited there.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::Readable;
use aai_app::repos::sync::{
    BranchAssignmentRecord, CleanupRequest, CleanupResult, OpenAgentBranch, RepoSyncView,
    RetargetConfirmation, SettingsChange, SettingsPatch, StaleBranch, SyncPlan, SyncRun,
    WorkBranchPreview,
};
use aai_app::repos::{RepoApproval, RepoApprovalOutcome};
use aai_core::id::{EmployeeId, TaskId};
use tauri::State;

#[tauri::command]
pub async fn repo_sync_list(state: State<'_, AppState>) -> ApiResult<Vec<RepoSyncView>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.repo_sync_list_for(&actor).await?)
}

/// Fetches first; for the work-branch dropdown.
#[tauri::command]
pub async fn repo_sync_remote_branches(
    state: State<'_, AppState>,
    repository_id: String,
) -> ApiResult<Vec<String>> {
    Ok(state
        .reading(Readable::repository(&repository_id)?)
        .await?
        .repo_sync_remote_branches(&repository_id)
        .await?)
}

#[tauri::command]
pub async fn repo_sync_work_branch_preview(
    state: State<'_, AppState>,
    repository_id: String,
    to: String,
) -> ApiResult<WorkBranchPreview> {
    Ok(state
        .reading(Readable::repository(&repository_id)?)
        .await?
        .repo_sync_work_branch_preview(&repository_id, &to)
        .await?)
}

#[tauri::command]
pub async fn repo_sync_settings_set(
    state: State<'_, AppState>,
    repository_id: String,
    patch: SettingsPatch,
) -> ApiResult<SettingsChange> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .repo_sync_settings_set(&actor, &repository_id, patch)
        .await?)
}

#[tauri::command]
pub async fn repo_sync_confirm_retarget(
    state: State<'_, AppState>,
    repository_id: String,
    branches: Vec<String>,
) -> ApiResult<RetargetConfirmation> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .repo_sync_confirm_retarget(&actor, &repository_id, &branches)
        .await?)
}

#[tauri::command]
pub async fn repo_sync_agent_branches(
    state: State<'_, AppState>,
    repository_id: String,
) -> ApiResult<Vec<OpenAgentBranch>> {
    Ok(state
        .reading(Readable::repository(&repository_id)?)
        .await?
        .repo_sync_agent_branches(&repository_id)
        .await?)
}

#[tauri::command]
pub async fn repo_sync_stale_branches(
    state: State<'_, AppState>,
    repository_id: String,
) -> ApiResult<Vec<StaleBranch>> {
    Ok(state
        .reading(Readable::repository(&repository_id)?)
        .await?
        .repo_sync_stale_branches(&repository_id)
        .await?)
}

/// The dry run: fetches, changes no branch.
#[tauri::command]
pub async fn repo_sync_preview(
    state: State<'_, AppState>,
    repository_id: String,
) -> ApiResult<SyncPlan> {
    Ok(state
        .reading(Readable::repository(&repository_id)?)
        .await?
        .repo_sync_preview(&repository_id)
        .await?)
}

#[tauri::command]
pub async fn repo_sync_now(
    state: State<'_, AppState>,
    repository_id: String,
) -> ApiResult<SyncRun> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.repo_sync_now(&actor, &repository_id).await?)
}

#[tauri::command]
pub async fn repo_sync_history(
    state: State<'_, AppState>,
    repository_id: String,
    limit: u32,
) -> ApiResult<Vec<SyncRun>> {
    Ok(state
        .reading(Readable::repository(&repository_id)?)
        .await?
        .repo_sync_history(&repository_id, limit)
        .await?)
}

#[tauri::command]
pub async fn repo_sync_assign_branch(
    state: State<'_, AppState>,
    repository_id: String,
    branch: String,
    task_id: TaskId,
    employee_id: EmployeeId,
) -> ApiResult<BranchAssignmentRecord> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .repo_sync_assign_branch(&actor, &repository_id, &branch, task_id, employee_id)
        .await?)
}

#[tauri::command]
pub async fn repo_sync_release_branch(
    state: State<'_, AppState>,
    repository_id: String,
    branch: String,
) -> ApiResult<BranchAssignmentRecord> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .repo_sync_release_branch(&actor, &repository_id, &branch)
        .await?)
}

/// Ask to delete stale agent branches: files an approval item, deletes nothing.
#[tauri::command]
pub async fn repo_sync_request_cleanup(
    state: State<'_, AppState>,
    repository_id: String,
    branches: Vec<String>,
) -> ApiResult<CleanupRequest> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .repo_sync_request_cleanup(&actor, &repository_id, &branches)
        .await?)
}

/// Carry out an approved cleanup request (once).
#[tauri::command]
pub async fn repo_sync_execute_cleanup(
    state: State<'_, AppState>,
    request_id: String,
) -> ApiResult<CleanupResult> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .repo_sync_execute_cleanup(&actor, &request_id)
        .await?)
}

/// Pushes and cleanups waiting for the owner, then recent decisions.
#[tauri::command]
pub async fn repo_sync_approvals(
    state: State<'_, AppState>,
    repository_id: String,
    limit: u32,
) -> ApiResult<Vec<RepoApproval>> {
    Ok(state
        .reading(Readable::repository(&repository_id)?)
        .await?
        .repo_approvals(&repository_id, limit)
        .await?)
}

#[tauri::command]
pub async fn repo_sync_approval_decide(
    state: State<'_, AppState>,
    approval_id: String,
    approve: bool,
) -> ApiResult<RepoApprovalOutcome> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .repo_approval_decide(&actor, &approval_id, approve)
        .await?)
}
