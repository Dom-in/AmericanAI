//! "Own this result" jobs. Reading needs the company to be one of the
//! user's; creating, starting, changing and stopping one is a signed-in
//! person's decision, authorised and audited by `AppCore`.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::Readable;
use aai_app::outcomes::{NewOutcome, OutcomeLimits, OutcomeStart, OutcomeView};
use aai_core::id::CompanyId;
use tauri::State;

#[tauri::command]
pub async fn outcome_jobs(
    state: State<'_, AppState>,
    company_id: CompanyId,
) -> ApiResult<Vec<OutcomeView>> {
    Ok(state
        .reading(Readable::Company(company_id))
        .await?
        .outcome_jobs(company_id)
        .await?)
}

/// Write a job down; nothing starts.
#[tauri::command]
pub async fn outcome_job_create(
    state: State<'_, AppState>,
    job: NewOutcome,
) -> ApiResult<OutcomeView> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.outcome_job_create(&actor, job).await?)
}

#[tauri::command]
pub async fn outcome_job_start(state: State<'_, AppState>, id: String) -> ApiResult<OutcomeStart> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.outcome_job_start(&actor, &id).await?)
}

#[tauri::command]
pub async fn outcome_job_pause(state: State<'_, AppState>, id: String) -> ApiResult<OutcomeView> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.outcome_job_pause(&actor, &id).await?)
}

#[tauri::command]
pub async fn outcome_job_resume(state: State<'_, AppState>, id: String) -> ApiResult<OutcomeStart> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.outcome_job_resume(&actor, &id).await?)
}

#[tauri::command]
pub async fn outcome_job_stop(state: State<'_, AppState>, id: String) -> ApiResult<OutcomeView> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.outcome_job_stop(&actor, &id).await?)
}

/// New limits for a job that has not ended.
#[tauri::command]
pub async fn outcome_job_limits(
    state: State<'_, AppState>,
    id: String,
    limits: OutcomeLimits,
) -> ApiResult<OutcomeStart> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.outcome_job_limits(&actor, &id, limits).await?)
}
