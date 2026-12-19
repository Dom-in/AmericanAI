//! Phone approvals over Telegram (aai-ownerlink). Not connected yet: the
//! crate is unfinished (§2.22, §3.7).

use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use tauri::State;

const FEATURE: &str = "Telegram phone approvals";

#[tauri::command]
pub async fn ownerlink_status(_state: State<'_, AppState>) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn ownerlink_setup(
    _state: State<'_, AppState>,
    _token: String,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn ownerlink_pair(_state: State<'_, AppState>) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn ownerlink_cancel_pairing(_state: State<'_, AppState>) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn ownerlink_unpair(_state: State<'_, AppState>) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn ownerlink_pause(_state: State<'_, AppState>) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn ownerlink_resume(_state: State<'_, AppState>) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn ownerlink_test(_state: State<'_, AppState>) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn ownerlink_disable(
    _state: State<'_, AppState>,
    _confirmed: bool,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn ownerlink_events(
    _state: State<'_, AppState>,
    _limit: i64,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}
