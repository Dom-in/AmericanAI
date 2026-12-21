//! Steer a running employee with a note (aai-app steer.rs). aai-app
//! authorises it as `run.note` (a signed-in person, role and company scope;
//! refusals audited) and audits every note sent. A note never changes grants.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::steer::{NoteRequest, NoteView, SentNote};
use aai_core::id::{RunId, TaskId};
use tauri::State;

#[tauri::command]
pub async fn note_send(state: State<'_, AppState>, request: NoteRequest) -> ApiResult<SentNote> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.send_note(&actor, request).await?)
}

/// The notes a run read and those still waiting that it may take.
#[tauri::command]
pub async fn run_notes(state: State<'_, AppState>, run_id: RunId) -> ApiResult<Vec<NoteView>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.run_notes(&actor, run_id).await?)
}

/// Every note sent for a task, oldest first.
#[tauri::command]
pub async fn task_notes(state: State<'_, AppState>, task_id: TaskId) -> ApiResult<Vec<NoteView>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.task_notes(&actor, task_id).await?)
}
