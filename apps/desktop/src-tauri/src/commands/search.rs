//! Global search for the command palette.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::search::{GlobalSearchQuery, GlobalSearchResults};
use tauri::State;

/// Companies, employees, tasks, projects, conversations and messages matching the text.
#[tauri::command]
pub async fn global_search(
    state: State<'_, AppState>,
    query: GlobalSearchQuery,
) -> ApiResult<GlobalSearchResults> {
    Ok(state.core.global_search(query).await?)
}
