//! MCP servers, skills and their grants. Reading is open to the webview;
//! every change is made as the signed-in session and authorised and audited
//! by `AppCore` (see `aai_app::extensions`).

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::Readable;
use aai_app::extensions::grants::ExtensionGrant;
use aai_app::extensions::mcp::{
    McpServerId, McpServerView, McpTool, McpTrust, NewServerInput, ToolSyncReport,
};
use aai_app::extensions::skills::{
    AssignScope, SkillAssignment, SkillPackage, SkillPackageView, SkillPermissions, SkillReview,
};
use aai_core::RiskLevel;
use aai_core::id::{CompanyId, EmployeeId};
use std::collections::BTreeMap;
use tauri::State;

#[tauri::command]
pub async fn mcp_servers(state: State<'_, AppState>) -> ApiResult<Vec<McpServerView>> {
    Ok(state.signed_in().await?.mcp_servers().await?)
}

#[tauri::command]
pub async fn mcp_server_add(
    state: State<'_, AppState>,
    input: NewServerInput,
) -> ApiResult<McpServerView> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.mcp_server_add(&actor, input).await?)
}

#[tauri::command]
pub async fn mcp_approve_launch(
    state: State<'_, AppState>,
    id: McpServerId,
    spec_hash: String,
) -> ApiResult<McpServerView> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .mcp_approve_launch(&actor, id, &spec_hash)
        .await?)
}

/// Connect (starting an approved local program) and read the tool list.
#[tauri::command]
pub async fn mcp_refresh_tools(
    state: State<'_, AppState>,
    id: McpServerId,
) -> ApiResult<ToolSyncReport> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.mcp_refresh_tools(&actor, id).await?)
}

#[tauri::command]
pub async fn mcp_set_tool(
    state: State<'_, AppState>,
    id: McpServerId,
    tool: String,
    definition_hash: Option<String>,
    enable: bool,
) -> ApiResult<McpTool> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .mcp_set_tool(&actor, id, &tool, definition_hash.as_deref(), enable)
        .await?)
}

/// Make every employee call of a tool wait for the owner, or go back to the company's policy.
#[tauri::command]
pub async fn mcp_set_tool_approval(
    state: State<'_, AppState>,
    id: McpServerId,
    tool: String,
    required: bool,
) -> ApiResult<McpTool> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .mcp_set_tool_approval(&actor, id, &tool, required)
        .await?)
}

#[tauri::command]
pub async fn mcp_update_server(
    state: State<'_, AppState>,
    id: McpServerId,
    trust: Option<McpTrust>,
    enabled: Option<bool>,
    this_pc_only: Option<bool>,
) -> ApiResult<McpServerView> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .mcp_update_server(&actor, id, trust, enabled, this_pc_only)
        .await?)
}

#[tauri::command]
pub async fn mcp_server_remove(state: State<'_, AppState>, id: McpServerId) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.mcp_server_remove(&actor, id).await?)
}

#[tauri::command]
pub async fn mcp_approve_for_employees(
    state: State<'_, AppState>,
    id: McpServerId,
    tool_list_hash: String,
    risk_overrides: BTreeMap<String, RiskLevel>,
) -> ApiResult<McpServerView> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .mcp_approve_for_employees(&actor, id, &tool_list_hash, risk_overrides)
        .await?)
}

#[tauri::command]
pub async fn mcp_revoke_for_employees(
    state: State<'_, AppState>,
    id: McpServerId,
) -> ApiResult<McpServerView> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.mcp_revoke_for_employees(&actor, id).await?)
}

#[tauri::command]
pub async fn skill_packages(state: State<'_, AppState>) -> ApiResult<Vec<SkillPackageView>> {
    Ok(state.signed_in().await?.skill_packages().await?)
}

#[tauri::command]
pub async fn skill_package_set_enabled(
    state: State<'_, AppState>,
    package_id: String,
    enabled: bool,
) -> ApiResult<SkillPackage> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .skill_package_set_enabled(&actor, &package_id, enabled)
        .await?)
}

#[tauri::command]
pub async fn skill_review(
    state: State<'_, AppState>,
    package_id: String,
    version: String,
) -> ApiResult<SkillReview> {
    Ok(state
        .signed_in()
        .await?
        .skill_review(&package_id, &version)
        .await?)
}

/// Copy a folder or `.zip` on this computer into review; nothing in it runs.
#[tauri::command]
pub async fn skill_stage(state: State<'_, AppState>, path: String) -> ApiResult<SkillReview> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.skill_stage(&actor, &path).await?)
}

#[tauri::command]
pub async fn skill_approve(
    state: State<'_, AppState>,
    package_id: String,
    version: String,
    content_hash: String,
    granted: SkillPermissions,
    acknowledge_findings: bool,
) -> ApiResult<SkillPackage> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .skill_approve(
            &actor,
            &package_id,
            &version,
            &content_hash,
            granted,
            acknowledge_findings,
        )
        .await?)
}

#[tauri::command]
pub async fn skill_reject(
    state: State<'_, AppState>,
    package_id: String,
    version: String,
    reason: String,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .skill_reject(&actor, &package_id, &version, &reason)
        .await?)
}

#[tauri::command]
pub async fn skill_uninstall(state: State<'_, AppState>, package_id: String) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.skill_uninstall(&actor, &package_id).await?)
}

#[tauri::command]
pub async fn skill_assign(
    state: State<'_, AppState>,
    package_id: String,
    name: String,
    scope: AssignScope,
    enabled: bool,
) -> ApiResult<Vec<SkillAssignment>> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .skill_assign(&actor, &package_id, &name, scope, enabled)
        .await?)
}

#[tauri::command]
pub async fn skill_unassign(
    state: State<'_, AppState>,
    package_id: String,
    name: String,
    scope: AssignScope,
) -> ApiResult<Vec<SkillAssignment>> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .skill_unassign(&actor, &package_id, &name, scope)
        .await?)
}

/// MCP servers and skills, with the company's and the employee's grants.
#[tauri::command]
pub async fn extension_grants(
    state: State<'_, AppState>,
    company_id: CompanyId,
    employee_id: Option<EmployeeId>,
) -> ApiResult<Vec<ExtensionGrant>> {
    Ok(state
        .reading(Readable::Company(company_id))
        .await?
        .extension_grants(company_id, employee_id)
        .await?)
}

#[tauri::command]
pub async fn extension_grant_set(
    state: State<'_, AppState>,
    company_id: CompanyId,
    employee_id: Option<EmployeeId>,
    tool: String,
    granted: bool,
    named: Vec<String>,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .extension_grant_switch(&actor, company_id, employee_id, &tool, granted, &named)
        .await?)
}
