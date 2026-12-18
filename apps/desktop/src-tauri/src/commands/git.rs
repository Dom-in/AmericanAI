//! Git accounts and connecting repositories (aai-git).
//!
//! `git_connect_repository` (clone + connect with defaults) is not connected
//! yet: it is built in aai-app by Batch C (INTEGRATION_PLAN.md §3.6, R6).

use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use aai_git::GitAccount;
use tauri::State;

/// The git accounts the owner connected. Tokens are never returned.
#[tauri::command]
pub async fn git_accounts_list(state: State<'_, AppState>) -> ApiResult<Vec<GitAccount>> {
    Ok(state.core.git.list_accounts().await?)
}

#[tauri::command]
pub async fn git_connect_repository(
    _state: State<'_, AppState>,
    _input: serde_json::Value,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected("Connecting a repository"))
}
