//! Where an outside agent works on a task (aai-app `ext_agents::place`).

use crate::error::ApiResult;
use crate::recovery::commands::show_folder;
use crate::state::AppState;
use aai_app::ext_agents::{PlaceChoice, TaskWorkPlace};
use aai_core::id::TaskId;
use tauri::State;

#[tauri::command]
pub async fn task_work_place(state: State<'_, AppState>, id: TaskId) -> ApiResult<TaskWorkPlace> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.task_work_place(&actor, id).await?)
}

/// The owner's choice; the task then goes on.
#[tauri::command]
pub async fn task_work_place_choose(
    state: State<'_, AppState>,
    id: TaskId,
    choice: PlaceChoice,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .task_work_place_choose(&actor, id, choice)
        .await?)
}

/// Show the task's folder in the file manager. The path comes from the app's
/// own record, never from the page.
#[tauri::command]
pub async fn task_folder_open(state: State<'_, AppState>, id: TaskId) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    show_folder(&state.core.task_folder(&actor, id).await?)
}
