//! A fact-based report of what one run did (aai-runreport), built from
//! recorded data only.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_core::id::RunId;
use aai_runreport::RunReport;
use tauri::State;

#[tauri::command]
pub async fn run_report(state: State<'_, AppState>, run_id: RunId) -> ApiResult<RunReport> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.run_report(&actor, run_id).await?)
}
