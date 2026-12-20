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
    let actor = state.owner.current().await?.actor();
    Ok(state.core.global_search_for(&actor, query).await?)
}
