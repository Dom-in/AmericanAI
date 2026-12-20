//! The Marketplace's Agents tab (`aai_app::jobs::market`). Every command
//! runs as the signed-in session: reading needs the company in scope, adding
//! and removing hiring options needs an owner or admin and is audited, all
//! checked by `AppCore`. Agent packages are fetched and approved through the Skills
//! commands (`skill_market_add`, `skill_approve`), never here.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::jobs::HireModelOption;
use aai_app::jobs::market::{AgentMarketplace, HiringOption};
use aai_core::id::CompanyId;
use tauri::State;

#[tauri::command]
pub async fn agent_marketplace(state: State<'_, AppState>) -> ApiResult<AgentMarketplace> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.agent_marketplace(&actor).await?)
}

#[tauri::command]
pub async fn agent_add_to_company(
    state: State<'_, AppState>,
    key: String,
    company_id: CompanyId,
) -> ApiResult<HiringOption> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .agent_add_to_company(&actor, &key, company_id)
        .await?)
}

#[tauri::command]
pub async fn agent_remove_from_company(
    state: State<'_, AppState>,
    company_id: CompanyId,
    key: String,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .agent_remove_from_company(&actor, company_id, &key)
        .await?)
}

#[tauri::command]
pub async fn company_hiring_options(
    state: State<'_, AppState>,
    company_id: CompanyId,
) -> ApiResult<Vec<HiringOption>> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .company_hiring_options(&actor, company_id)
        .await?)
}

/// The owner's connected models for the agent's recommended model class.
#[tauri::command]
pub async fn agent_model_fit(
    state: State<'_, AppState>,
    key: String,
    company_id: CompanyId,
) -> ApiResult<Vec<HireModelOption>> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .agent_model_fit(&actor, &key, company_id)
        .await?)
}
