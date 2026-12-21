//! File snapshots and restores (aai-undo). Restoring goes through aai-app,
//! which authorises it as `files.restore` (role, company scope, session and
//! policy; refusals audited), writes each restore record to the audit trail
//! and announces `FilesRestored`. Reading a run's changes (the diffs) is
//! authorised as `run.view` in the run's company.

use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use aai_app::Change;
use aai_core::CoreError;
use aai_core::id::RunId;
use aai_undo::{RestoreOptions, RestoreRecord, RunChanges, RunInfo, SeenFile};
use std::path::PathBuf;
use tauri::State;

#[tauri::command]
pub async fn undo_recent_runs(state: State<'_, AppState>, limit: u32) -> ApiResult<Vec<RunInfo>> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .undo_recent_runs(&actor, limit.clamp(1, 500) as usize)
        .await?)
}

#[tauri::command]
pub async fn undo_changes(state: State<'_, AppState>, run_id: RunId) -> ApiResult<RunChanges> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.run_changes(&actor, run_id).await?)
}

/// `seen`: the files as the page showed them. If the run has changed them
/// since, nothing is restored and the owner is asked to look again.
#[tauri::command]
pub async fn undo_restore_run(
    state: State<'_, AppState>,
    run_id: RunId,
    seen: Vec<SeenFile>,
    force: bool,
) -> ApiResult<Vec<RestoreRecord>> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .restore_seen_run_files(&actor, run_id, &seen, RestoreOptions { force })
        .await
        .map_err(|e| match e {
            CoreError::Conflict(_) => ApiError::keyed(e, "undo.files_changed"),
            e => e.into(),
        })?)
}

#[tauri::command]
pub async fn undo_restore_file(
    state: State<'_, AppState>,
    run_id: RunId,
    path: PathBuf,
    force: bool,
) -> ApiResult<RestoreRecord> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .restore_run_file(&actor, run_id, &path, RestoreOptions { force })
        .await?)
}

/// Keep a run's snapshots past retention (or let them go again).
#[tauri::command]
pub async fn undo_set_kept(state: State<'_, AppState>, run_id: RunId, kept: bool) -> ApiResult<()> {
    state.changing(Change::Run(run_id)).await?;
    Ok(state.core.undo.set_kept(run_id, kept).await?)
}
