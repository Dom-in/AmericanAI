//! The line under a conversation or run: what is true now, and "Keep going"
//! (aai-app run_status.rs, which authorises and audits).

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::ActiveWork;
use aai_app::run_status::RunStatusLine;
use aai_core::id::{EmployeeId, RunId};
use tauri::State;

#[tauri::command]
pub async fn run_status(state: State<'_, AppState>, run_id: RunId) -> ApiResult<RunStatusLine> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.run_status(&actor, run_id).await?)
}

/// For an employee's conversation; `null` when they never worked.
#[tauri::command]
pub async fn employee_run_status(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
) -> ApiResult<Option<RunStatusLine>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.employee_run_status(&actor, employee_id).await?)
}

/// Continue a stopped run, or start its task again when the run is over.
#[tauri::command]
pub async fn run_keep_going(state: State<'_, AppState>, run_id: RunId) -> ApiResult<ActiveWork> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.keep_going(&actor, run_id).await?)
}
