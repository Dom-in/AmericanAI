//! Project detection, check plans and build settings (aai-projectkit).
//! Not connected yet: the crate is unfinished (§2.19, §3.6).

use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use tauri::State;

const FEATURE: &str = "Project setup";

#[tauri::command]
pub async fn project_setup_get(
    _state: State<'_, AppState>,
    _repository_id: String,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn project_setup_detect(
    _state: State<'_, AppState>,
    _repository_id: String,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn project_plan_save(
    _state: State<'_, AppState>,
    _repository_id: String,
    _plan: serde_json::Value,
    _revision: i64,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn project_plan_reset(
    _state: State<'_, AppState>,
    _repository_id: String,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn project_build_settings_set(
    _state: State<'_, AppState>,
    _repository_id: String,
    _settings: serde_json::Value,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn project_prereqs_check(
    _state: State<'_, AppState>,
    _repository_id: String,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn project_preview_rules(
    _state: State<'_, AppState>,
    _repository_id: String,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}
