//! Missing tools and their installs (aai-projectkit install). Not connected
//! yet: the crate is unfinished (§2.19, §3.6).

use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use tauri::State;

const FEATURE: &str = "Installing missing tools";

#[tauri::command]
pub async fn prereqs_list_missing(_state: State<'_, AppState>) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn prereqs_request_install(
    _state: State<'_, AppState>,
    _prereq_id: String,
    _assignee: serde_json::Value,
    _accept_licence: bool,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn prereqs_install_status(
    _state: State<'_, AppState>,
    _request_id: String,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn prereqs_cancel_install(
    _state: State<'_, AppState>,
    _request_id: String,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn prereqs_dismiss(
    _state: State<'_, AppState>,
    _prereq_id: String,
    _until: serde_json::Value,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn prereqs_list_assignees(
    _state: State<'_, AppState>,
    _prereq_id: String,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn prereqs_open_download_page(
    _state: State<'_, AppState>,
    _prereq_id: String,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}
