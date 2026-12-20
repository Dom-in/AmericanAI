//! What an employee is holding in its context, and "Compact now" (aai-app
//! context_meter.rs). aai-app authorises both and audits the compaction
//! (`run.compact`); neither calls a model.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::context_meter::{CompactResult, ContextMeter, ContextTarget};
use aai_core::id::RunId;
use tauri::State;

/// `null` when the employee has no work under way.
#[tauri::command]
pub async fn context_meter(
    state: State<'_, AppState>,
    target: ContextTarget,
) -> ApiResult<Option<ContextMeter>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.context_meter(&actor, target).await?)
}

#[tauri::command]
pub async fn context_compact(
    state: State<'_, AppState>,
    run_id: RunId,
) -> ApiResult<CompactResult> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.context_compact(&actor, run_id).await?)
}
