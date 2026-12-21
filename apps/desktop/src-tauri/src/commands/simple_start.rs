//! The guided start: the models a first employee could use, and creating the
//! company and the employee (`aai_app::simple_start`).
//! Nothing here calls a model; that happens when the owner sends a message.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::simple_start::{SimpleStartRequest, SimpleStarted, StartAi, StartModel};
use aai_core::id::EmployeeId;
use tauri::State;

/// Connected models a first employee could use, best first.
#[tauri::command]
pub async fn simple_start_models(state: State<'_, AppState>) -> ApiResult<Vec<StartModel>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.simple_start_models(&actor).await?)
}

/// The guided start's "Start" button. Authorised and audited as the
/// signed-in session.
#[tauri::command]
pub async fn simple_start_begin(
    state: State<'_, AppState>,
    request: SimpleStartRequest,
) -> ApiResult<SimpleStarted> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.simple_start_begin(&actor, &request).await?)
}

/// "Connect an AI" for an employee the guided start made without one.
#[tauri::command]
pub async fn simple_start_connect(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
    ai: StartAi,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .simple_start_connect(&actor, employee_id, &ai)
        .await?)
}
