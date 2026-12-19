//! Watching CI on agents' pull requests (aai-ciwatch). Not connected yet:
//! its client, task-sink and gate adapters are Batch C's (§2.18, §3.6).

use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use tauri::State;

const FEATURE: &str = "CI watching";

#[tauri::command]
pub async fn ci_watch_status(
    _state: State<'_, AppState>,
    _repository_id: String,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn ci_watch_pr_status(
    _state: State<'_, AppState>,
    _repository_id: String,
    _pr_number: u64,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn ci_watch_settings_get(
    _state: State<'_, AppState>,
    _repository_id: String,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn ci_watch_settings_set(
    _state: State<'_, AppState>,
    _repository_id: String,
    _settings: serde_json::Value,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}
