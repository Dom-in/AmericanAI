//! The Agents tab: vendor agent CLIs signed in with the owner's own
//! subscription (aai-extagent). Not connected yet: every command returns
//! `not_connected` (INTEGRATION_PLAN.md §3.2, Batch B). Argument types are
//! JSON until the crate is wired; the owning batch gives them their types.

use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use tauri::State;

const FEATURE: &str = "Signing in to an agent with a subscription";

#[tauri::command]
pub async fn ext_agents_list(_state: State<'_, AppState>) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn ext_agent_save(
    _state: State<'_, AppState>,
    _spec: serde_json::Value,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn ext_agent_set_enabled(
    _state: State<'_, AppState>,
    _id: String,
    _enabled: bool,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn ext_agent_remove(
    _state: State<'_, AppState>,
    _id: String,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn ext_agent_status(
    _state: State<'_, AppState>,
    _id: String,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn ext_agent_open_login(
    _state: State<'_, AppState>,
    _id: String,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn ext_agent_approvals(_state: State<'_, AppState>) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}

#[tauri::command]
pub async fn ext_agent_decide(
    _state: State<'_, AppState>,
    _id: String,
    _approve: bool,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected(FEATURE))
}
