//! Suggested work: the owner's switch per company and what waits. Adding or
//! dismissing a suggestion goes through the staff proposal commands.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::suggested_work::SuggestedWork;
use aai_core::id::CompanyId;
use tauri::State;

/// The switch, today's use, waiting suggestions and the last question.
#[tauri::command]
pub async fn suggested_work(
    state: State<'_, AppState>,
    company_id: CompanyId,
) -> ApiResult<SuggestedWork> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.suggested_work(&actor, company_id).await?)
}

/// Switch it on or off as the signed-in person.
#[tauri::command]
pub async fn suggested_work_set(
    state: State<'_, AppState>,
    company_id: CompanyId,
    enabled: bool,
    daily_limit: u32,
) -> ApiResult<SuggestedWork> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .suggested_work_set(&actor, company_id, enabled, daily_limit)
        .await?)
}
