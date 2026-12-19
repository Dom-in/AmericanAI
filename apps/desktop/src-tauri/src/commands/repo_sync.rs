//! Keeping agent branches up to date with a repository (aai-reposync).
//! Not connected yet: the sync guard and rebase-task adapters are Batch C's
//! (INTEGRATION_PLAN.md §2.17, §3.6). Every command returns `not_connected`.

use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use tauri::State;

const FEATURE: &str = "Repository sync";

#[tauri::command]
pub async fn repo_sync_list(_state: State<'_, AppState>) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn repo_sync_remote_branches(
    _state: State<'_, AppState>,
    _repository_id: String,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn repo_sync_work_branch_preview(
    _state: State<'_, AppState>,
    _repository_id: String,
    _to: String,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn repo_sync_settings_set(
    _state: State<'_, AppState>,
    _repository_id: String,
    _patch: serde_json::Value,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn repo_sync_confirm_retarget(
    _state: State<'_, AppState>,
    _repository_id: String,
    _branches: Vec<String>,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn repo_sync_agent_branches(
    _state: State<'_, AppState>,
    _repository_id: String,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn repo_sync_stale_branches(
    _state: State<'_, AppState>,
    _repository_id: String,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn repo_sync_preview(
    _state: State<'_, AppState>,
    _repository_id: String,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn repo_sync_now(
    _state: State<'_, AppState>,
    _repository_id: String,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn repo_sync_history(
    _state: State<'_, AppState>,
    _repository_id: String,
    _limit: u32,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn repo_sync_assign_branch(
    _state: State<'_, AppState>,
    _repository_id: String,
    _branch: String,
    _task_id: String,
    _employee_id: String,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn repo_sync_release_branch(
    _state: State<'_, AppState>,
    _repository_id: String,
    _branch: String,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}
