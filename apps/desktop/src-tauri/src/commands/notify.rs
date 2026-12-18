//! Desktop notifications (aai-notify). Not connected yet: the crate is
//! unfinished and the notification plugin is not added (§2.21, §3.7).

use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use tauri::State;

const FEATURE: &str = "Desktop notifications";

#[tauri::command]
pub async fn notify_prefs_get(_state: State<'_, AppState>) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn notify_prefs_set(
    _state: State<'_, AppState>,
    _prefs: serde_json::Value,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn notify_focus(
    _state: State<'_, AppState>,
    _screen: String,
    _id: Option<String>,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}
