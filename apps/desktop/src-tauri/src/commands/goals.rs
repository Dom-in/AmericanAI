//! Company goals and the projects and tasks linked to them. Every
//! command acts as the signed-in person: `AppCore` checks that they may view
//! or change the company, and audits changes.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::goals::{CompanyGoals, Goal, GoalEdit, GoalId, GoalTarget};
use aai_core::id::CompanyId;
use tauri::State;

#[tauri::command]
pub async fn company_goals(
    state: State<'_, AppState>,
    company_id: CompanyId,
) -> ApiResult<CompanyGoals> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.company_goals(&actor, company_id).await?)
}

/// Create a goal (no `id`) or change one.
#[tauri::command]
pub async fn company_goal_save(
    state: State<'_, AppState>,
    company_id: CompanyId,
    id: Option<GoalId>,
    edit: GoalEdit,
) -> ApiResult<Goal> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .company_goal_save(&actor, company_id, id, edit)
        .await?)
}

/// Link a project or task to a goal, or with no `goal_id` take its link away.
#[tauri::command]
pub async fn company_goal_link(
    state: State<'_, AppState>,
    company_id: CompanyId,
    target: GoalTarget,
    goal_id: Option<GoalId>,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .company_goal_link(&actor, company_id, target, goal_id)
        .await?)
}
