//! External agents: vendor coding-agent CLIs (Claude Code, Gemini CLI,
//! Copilot CLI, ...) signed in with the owner's own account through the
//! vendor's CLI, or run with an API key the owner stored (aai-extagent via
//! `aai_app::ext_agents`). Every change takes the signed-in person from the
//! session and is authorised and audited in the core.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::Readable;
use aai_app::ext_agents::{
    ExtAgentRepo, ExtAgentSpec, ExtAgentView, ExtApproval, LimitPlan, LimitPlanView, LoginWindow,
    StoredExtAgent,
};
use aai_core::id::{CompanyId, EmployeeId};
use tauri::State;

/// Saved agents and the presets not added yet, with installed / version /
/// sign-in state and whether access is account-based or by API key.
#[tauri::command]
pub async fn ext_agents_list(state: State<'_, AppState>) -> ApiResult<Vec<ExtAgentView>> {
    Ok(state
        .reading(Readable::EveryCompany)
        .await?
        .ext_agents_list()
        .await?)
}

#[tauri::command]
pub async fn ext_agent_save(
    state: State<'_, AppState>,
    spec: ExtAgentSpec,
) -> ApiResult<StoredExtAgent> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.ext_agent_save(&actor, spec).await?)
}

#[tauri::command]
pub async fn ext_agent_set_enabled(
    state: State<'_, AppState>,
    id: String,
    enabled: bool,
) -> ApiResult<StoredExtAgent> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .ext_agent_set_enabled(&actor, &id, enabled)
        .await?)
}

#[tauri::command]
pub async fn ext_agent_remove(state: State<'_, AppState>, id: String) -> ApiResult<bool> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.ext_agent_remove(&actor, &id).await?)
}

#[tauri::command]
pub async fn ext_agent_status(state: State<'_, AppState>, id: String) -> ApiResult<ExtAgentView> {
    Ok(state
        .reading(Readable::EveryCompany)
        .await?
        .ext_agent_status(&id)
        .await?)
}

/// Opens the vendor CLI's own sign-in in a visible window. Resolves as soon
/// as the window is open; poll `ext_agent_status` afterwards.
#[tauri::command]
pub async fn ext_agent_open_login(
    state: State<'_, AppState>,
    id: String,
) -> ApiResult<LoginWindow> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.ext_agent_open_login(&actor, &id).await?)
}

#[tauri::command]
pub async fn ext_agent_approvals(state: State<'_, AppState>) -> ApiResult<Vec<ExtApproval>> {
    Ok(state
        .reading(Readable::EveryCompany)
        .await?
        .ext_agent_approvals()
        .await?)
}

/// First uses the owner said no to that still hold.
#[tauri::command]
pub async fn ext_agent_refusals(state: State<'_, AppState>) -> ApiResult<Vec<ExtApproval>> {
    Ok(state
        .reading(Readable::EveryCompany)
        .await?
        .ext_agent_refusals()
        .await?)
}

/// Ask the question of a refused first use again. Allows nothing by itself.
#[tauri::command]
pub async fn ext_agent_ask_again(state: State<'_, AppState>, id: String) -> ApiResult<ExtApproval> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.ext_agent_ask_again(&actor, &id).await?)
}

#[tauri::command]
pub async fn ext_agent_decide(
    state: State<'_, AppState>,
    id: String,
    approve: bool,
) -> ApiResult<ExtApproval> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.ext_agent_decide(&actor, &id, approve).await?)
}

/// The company's connected repositories and whether the owner trusts each
/// for CLIs that load repository configuration.
#[tauri::command]
pub async fn ext_agent_repos(
    state: State<'_, AppState>,
    company_id: CompanyId,
) -> ApiResult<Vec<ExtAgentRepo>> {
    Ok(state
        .reading(Readable::Company(company_id))
        .await?
        .ext_agent_repos(company_id)
        .await?)
}

/// Trust (or stop trusting) a repository's configuration for external agents.
#[tauri::command]
pub async fn ext_agent_set_repo_trusted(
    state: State<'_, AppState>,
    company_id: CompanyId,
    repository_id: String,
    trusted: bool,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .ext_agent_set_repo_trusted(&actor, company_id, &repository_id, trusted)
        .await?)
}

/// The external agent an employee works through, if any.
#[tauri::command]
pub async fn ext_agent_staffing(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
) -> ApiResult<Option<String>> {
    Ok(state
        .reading(Readable::Employee(employee_id))
        .await?
        .ext_agent_staffing(employee_id)
        .await?)
}

/// Staff an employee on an external agent (`agent_id`), or back on
/// AmericanAI's own engine (`null`).
#[tauri::command]
pub async fn ext_agent_set_staffing(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
    agent_id: Option<String>,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .ext_agent_set_staffing(&actor, employee_id, agent_id.as_deref())
        .await?)
}

/// What happens when the employee's agent app reaches its usage limit: wait
/// for the reset, or the owner's backups carry on until then.
#[tauri::command]
pub async fn ext_agent_limit_plan(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
) -> ApiResult<LimitPlanView> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.ext_agent_limit_plan(&actor, employee_id).await?)
}

/// Set it: owner or admin only, audited. Another account or login of the
/// same vendor's app is refused as a backup.
#[tauri::command]
pub async fn ext_agent_set_limit_plan(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
    plan: LimitPlan,
) -> ApiResult<LimitPlanView> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .ext_agent_set_limit_plan(&actor, employee_id, plan)
        .await?)
}

/// Let an employee change files in their tasks; tasks held for it go on.
#[tauri::command]
pub async fn ext_agent_allow_files(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
) -> ApiResult<usize> {
    let actor = state.owner.current().await?.actor();
    let started = state
        .core
        .ext_agent_allow_files(&actor, employee_id)
        .await?;
    Ok(started.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The webview sends a preset back as it received it from `ext_agents_list`.
    #[test]
    fn a_listed_preset_round_trips_as_a_save_argument() {
        for preset in aai_app::ext_agents::ext_presets::all() {
            let json = serde_json::to_value(&preset).unwrap();
            let back: ExtAgentSpec = serde_json::from_value(json).unwrap();
            assert_eq!(back, preset);
        }
    }
}

/// The coding apps connected in AI accounts, for the boss pickers: which can
/// be a company's boss and, for the others, why not.
#[tauri::command]
pub async fn boss_app_choices(
    state: State<'_, AppState>,
) -> ApiResult<Vec<aai_app::boss_app::BossAppChoice>> {
    Ok(state
        .reading(Readable::EveryCompany)
        .await?
        .boss_app_choices()
        .await?)
}

/// The coding app a boss plans and answers in, if any.
#[tauri::command]
pub async fn boss_app_of(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
) -> ApiResult<Option<String>> {
    Ok(state
        .reading(Readable::Employee(employee_id))
        .await?
        .boss_app_of(employee_id)
        .await?)
}

/// Put a company's boss on a coding app (`agent_id`), or back on AI
/// accounts (`null`). The owner only.
#[tauri::command]
pub async fn boss_app_set(
    state: State<'_, AppState>,
    company_id: CompanyId,
    agent_id: Option<String>,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .boss_app_set(&actor, company_id, agent_id.as_deref())
        .await?)
}
