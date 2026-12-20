use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::{ActivityPage, ActivityQuery};
use tauri::State;

/// One page of the event log, newest first, optionally filtered by kind.
#[tauri::command]
pub async fn activity_list(
    state: State<'_, AppState>,
    query: ActivityQuery,
) -> ApiResult<ActivityPage> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.activity_for(&actor, query).await?)
}
