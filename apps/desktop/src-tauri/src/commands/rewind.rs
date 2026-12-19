//! Rewind a run to step N (aai-app rewind.rs). aai-app authorises it as
//! `run.rewind` (role, company scope, session and policy; refusals audited),
//! audits it with one `files.restore` entry per file, and lists what happened outside the workspace as not undone.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::rewind::{RewindBranch, RewindOutcome, RewindPreview, RewindRequest};
use aai_core::id::RunId;
use tauri::State;

/// What rewinding to after `to_step` would change. Changes nothing.
#[tauri::command]
pub async fn run_rewind_preview(
    state: State<'_, AppState>,
    run_id: RunId,
    to_step: u32,
) -> ApiResult<RewindPreview> {
    Ok(state.core.rewind_preview(run_id, to_step).await?)
}

#[tauri::command]
pub async fn run_rewind(
    state: State<'_, AppState>,
    request: RewindRequest,
) -> ApiResult<RewindOutcome> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.rewind_run(&actor, request).await?)
}

/// What earlier rewinds of the run cut off, oldest first.
#[tauri::command]
pub async fn run_rewinds(
    state: State<'_, AppState>,
    run_id: RunId,
) -> ApiResult<Vec<RewindBranch>> {
    Ok(state.core.run_rewinds(run_id).await?)
}
