//! CEO planning: the owner's objective, the CEO's draft, review and approval.
//! Every step is taken as the signed-in human; `aai-app` authorises and audits it.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::PlanApproval;
use aai_app::Readable;
use aai_core::id::CompanyId;
use aai_planner::{Answer, PlanSessionId, PlanningSession};
use tauri::State;

#[tauri::command]
pub async fn planning_sessions(
    state: State<'_, AppState>,
    company_id: CompanyId,
) -> ApiResult<Vec<PlanningSession>> {
    Ok(state
        .reading(Readable::CompanyWork(company_id))
        .await?
        .planning_sessions(company_id)
        .await?)
}

#[tauri::command]
pub async fn planning_session(
    state: State<'_, AppState>,
    id: PlanSessionId,
) -> ApiResult<PlanningSession> {
    Ok(state
        .reading(Readable::Plan(id))
        .await?
        .planning_session(id)
        .await?)
}

/// Ask the company's CEO to draft a plan. Resolves when the draft is done (or failed).
#[tauri::command]
pub async fn plan_start(
    state: State<'_, AppState>,
    company_id: CompanyId,
    objective: String,
) -> ApiResult<PlanningSession> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .plan_start(&actor, company_id, &objective)
        .await?)
}

#[tauri::command]
pub async fn plan_revise(
    state: State<'_, AppState>,
    id: PlanSessionId,
    feedback: Option<String>,
    answers: Vec<Answer>,
) -> ApiResult<PlanningSession> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .plan_revise(&actor, id, feedback, answers)
        .await?)
}

#[tauri::command]
pub async fn plan_retry(
    state: State<'_, AppState>,
    id: PlanSessionId,
) -> ApiResult<PlanningSession> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.plan_retry(&actor, id).await?)
}

/// Approve the latest revision and create its project, milestones and tasks.
#[tauri::command]
pub async fn plan_approve(
    state: State<'_, AppState>,
    id: PlanSessionId,
) -> ApiResult<PlanApproval> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.plan_approve(&actor, id).await?)
}

#[tauri::command]
pub async fn plan_reject(
    state: State<'_, AppState>,
    id: PlanSessionId,
    reason: String,
) -> ApiResult<PlanningSession> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.plan_reject(&actor, id, &reason).await?)
}
