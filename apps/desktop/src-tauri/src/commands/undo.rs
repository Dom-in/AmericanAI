//! File snapshots and restores (aai-undo). Restoring needs a signed-in
//! person; each restore record is written to the audit trail as
//! `files.restore` and announced as `FilesRestored`.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::change_audit::ChangeRecord;
use aai_core::id::RunId;
use aai_core::{Event, EventKind};
use aai_undo::{RestoreOptions, RestoreRecord, RunChanges, RunInfo};
use serde_json::json;
use std::path::PathBuf;
use tauri::State;

#[tauri::command]
pub async fn undo_recent_runs(state: State<'_, AppState>, limit: u32) -> ApiResult<Vec<RunInfo>> {
    Ok(state.core.undo.recent_runs(limit.clamp(1, 500)).await?)
}

#[tauri::command]
pub async fn undo_changes(state: State<'_, AppState>, run_id: RunId) -> ApiResult<RunChanges> {
    Ok(state.core.undo.changes(run_id).await?)
}

async fn recorded(state: &AppState, actor: &aai_security::Actor, records: &[RestoreRecord]) {
    for r in records {
        state
            .core
            .record_change(
                actor,
                ChangeRecord::new("files.restore", "file")
                    .id(r.path.display())
                    .details(json!({
                        "run_id": r.run_id,
                        "employee_id": r.employee_id,
                        "outcome": r.outcome,
                        "detail": r.detail,
                        "forced": r.forced,
                        "replaced_hash": r.replaced_hash,
                    })),
            )
            .await;
    }
    if let Some(first) = records.first() {
        state.core.bus.publish(Event::new(
            EventKind::FilesRestored,
            format!("{} file(s) were restored from before a run", records.len()),
            json!({ "run_id": first.run_id, "employee_id": first.employee_id, "files": records.len() }),
        ));
    }
}

#[tauri::command]
pub async fn undo_restore_run(
    state: State<'_, AppState>,
    run_id: RunId,
    force: bool,
) -> ApiResult<Vec<RestoreRecord>> {
    let actor = state.owner.current().await?.actor();
    let records = state
        .core
        .undo
        .restore_run(run_id, &actor, RestoreOptions { force })
        .await?;
    recorded(&state, &actor, &records).await;
    Ok(records)
}

#[tauri::command]
pub async fn undo_restore_file(
    state: State<'_, AppState>,
    run_id: RunId,
    path: PathBuf,
    force: bool,
) -> ApiResult<RestoreRecord> {
    let actor = state.owner.current().await?.actor();
    let record = state
        .core
        .undo
        .restore_file(run_id, &path, &actor, RestoreOptions { force })
        .await?;
    recorded(&state, &actor, std::slice::from_ref(&record)).await;
    Ok(record)
}

/// Keep a run's snapshots past retention (or let them go again).
#[tauri::command]
pub async fn undo_set_kept(state: State<'_, AppState>, run_id: RunId, kept: bool) -> ApiResult<()> {
    state.owner.current().await?;
    Ok(state.core.undo.set_kept(run_id, kept).await?)
}
