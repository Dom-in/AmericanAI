//! Boss autopilot: one goal to the CEO, and the company carries it out.
//! Every step is taken as the signed-in human; `aai-app` checks and audits it.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::{AutopilotLimits, AutopilotProgress, AutopilotReport, Readable};
use aai_core::id::{CompanyId, ProjectId};
use aai_planner::PlanSessionId;
use tauri::State;

fn limits(max_hires: Option<u32>) -> AutopilotLimits {
    max_hires.map_or_else(AutopilotLimits::default, |max_hires| AutopilotLimits {
        max_hires,
    })
}

/// Give the CEO one goal. Resolves once the plan is drafted and, when it
/// needs no answers, the people are hired and the work has started.
#[tauri::command]
pub async fn autopilot_start(
    state: State<'_, AppState>,
    company_id: CompanyId,
    goal: String,
    max_hires: Option<u32>,
) -> ApiResult<AutopilotReport> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .autopilot_start(&actor, company_id, &goal, limits(max_hires))
        .await?)
}

/// "Hand to autopilot" on a drafted plan.
#[tauri::command]
pub async fn autopilot_session(
    state: State<'_, AppState>,
    id: PlanSessionId,
    max_hires: Option<u32>,
) -> ApiResult<AutopilotReport> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .autopilot_session(&actor, id, limits(max_hires))
        .await?)
}

#[tauri::command]
pub async fn autopilot_list(
    state: State<'_, AppState>,
    company_id: CompanyId,
) -> ApiResult<Vec<AutopilotProgress>> {
    Ok(state
        .reading(Readable::CompanyWork(company_id))
        .await?
        .autopilot_list(company_id)
        .await?)
}

#[tauri::command]
pub async fn autopilot_stop(state: State<'_, AppState>, project_id: ProjectId) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.autopilot_stop(&actor, project_id).await?)
}
