//! The team map's company-wide Start / Stop, and the Today panel's "Done today".

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::Readable;
use aai_app::team::{CompanyStartReport, CompanyWorkState};
use aai_app::views::TaskBrief;
use aai_core::id::CompanyId;
use chrono::{DateTime, Utc};
use tauri::State;

#[tauri::command]
pub async fn company_work_state(
    state: State<'_, AppState>,
    company_id: CompanyId,
) -> ApiResult<CompanyWorkState> {
    Ok(state
        .reading(Readable::Company(company_id))
        .await?
        .company_work_state(company_id)
        .await?)
}

/// Let the company work and start its assigned work. Audited.
#[tauri::command]
pub async fn company_work_start(
    state: State<'_, AppState>,
    company_id: CompanyId,
) -> ApiResult<CompanyStartReport> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.company_work_start(&actor, company_id).await?)
}

/// Stop the company's work after the steps in flight. Audited.
#[tauri::command]
pub async fn company_work_stop(
    state: State<'_, AppState>,
    company_id: CompanyId,
) -> ApiResult<CompanyWorkState> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.company_work_stop(&actor, company_id).await?)
}

/// Tasks completed since `since` (the webview sends local midnight).
#[tauri::command]
pub async fn tasks_completed_since(
    state: State<'_, AppState>,
    since: DateTime<Utc>,
) -> ApiResult<Vec<TaskBrief>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.tasks_completed_since_for(&actor, since).await?)
}
