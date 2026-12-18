//! Staffing (aai-staffing): tiers, requirements, overrides, chains and boss
//! setup. Reading is open to the webview; every change is made as the
//! signed-in session (the crate authorises it), recorded in the audit trail
//! and announced as `StaffingChanged`.
//!
//! Not connected yet (they need the connected model pool, the review-stats
//! source or the company wizard that Batch B builds in aai-app, §2.2/§3.3):
//! saving, checking, proposing and reverting chains, model options,
//! eligibility, tier suggestions, the connected pool, the draft-chain checks,
//! deciding boss proposals and `company_create_with_boss`.

use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use aai_app::change_audit::ChangeRecord;
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{Event, EventKind};
use aai_security::Actor;
use aai_staffing::{
    BossProposal, BossSetupMode, Chain, FamilyHint, ModelKey, Requirements, StoredChain,
    SuggestRules, Tier, TierAssignment, TierChange, UnratedOverride,
};
use serde::Serialize;
use serde_json::{Value, json};
use tauri::State;

const POOL: &str = "Staffing with the connected model pool";

/// Record a staffing change and tell the UI.
async fn changed(state: &AppState, actor: &Actor, action: &str, summary: String, details: Value) {
    state
        .core
        .record_change(
            actor,
            ChangeRecord::new(action, "staffing").details(details.clone()),
        )
        .await;
    state.core.bus.publish(Event::new(
        EventKind::StaffingChanged,
        summary,
        json!({ "change": action, "details": details }),
    ));
}

#[derive(Debug, Clone, Serialize)]
pub struct ChainEmployee {
    pub id: EmployeeId,
    pub name: String,
    pub role_label: String,
}

/// An employee's saved chain, with the version to send back on save.
#[derive(Debug, Clone, Serialize)]
pub struct ChainContext {
    pub employee: ChainEmployee,
    pub chain: Option<Chain>,
    pub version: Option<i64>,
}

#[tauri::command]
pub async fn staffing_get_chain(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
) -> ApiResult<ChainContext> {
    let e = state.core.org.get_employee(employee_id).await?;
    let stored = state.core.staffing.chain(employee_id).await?;
    Ok(ChainContext {
        employee: ChainEmployee {
            id: e.id,
            name: e.name,
            role_label: e.title,
        },
        version: stored.as_ref().map(|s| s.version),
        chain: stored.map(|s| s.chain),
    })
}

#[tauri::command]
pub async fn staffing_save_chain(
    _state: State<'_, AppState>,
    _employee_id: EmployeeId,
    _chain: Value,
    _scope: String,
    _expected_version: Option<i64>,
) -> ApiResult<Value> {
    Err(ApiError::not_connected(POOL))
}

#[tauri::command]
pub async fn staffing_propose_chain(
    _state: State<'_, AppState>,
    _employee_id: EmployeeId,
) -> ApiResult<Value> {
    Err(ApiError::not_connected(POOL))
}

#[tauri::command]
pub async fn staffing_check_chain(
    _state: State<'_, AppState>,
    _employee_id: EmployeeId,
    _chain: Value,
) -> ApiResult<Value> {
    Err(ApiError::not_connected(POOL))
}

#[tauri::command]
pub async fn staffing_model_options(_state: State<'_, AppState>) -> ApiResult<Value> {
    Err(ApiError::not_connected(POOL))
}

#[tauri::command]
pub async fn staffing_chain_history(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
) -> ApiResult<Vec<StoredChain>> {
    Ok(state.core.staffing.chain_history(employee_id).await?)
}

#[tauri::command]
pub async fn staffing_revert_chain(
    _state: State<'_, AppState>,
    _employee_id: EmployeeId,
    _to_version: i64,
    _expected_version: Option<i64>,
) -> ApiResult<Value> {
    Err(ApiError::not_connected(POOL))
}

#[tauri::command]
pub async fn staffing_eligibility(
    _state: State<'_, AppState>,
    _employee_id: EmployeeId,
) -> ApiResult<Value> {
    Err(ApiError::not_connected(POOL))
}

#[tauri::command]
pub async fn staffing_list_tiers(state: State<'_, AppState>) -> ApiResult<Vec<TierAssignment>> {
    Ok(state.core.staffing.list_tiers().await?)
}

#[tauri::command]
pub async fn staffing_set_tier(
    state: State<'_, AppState>,
    provider: String,
    model_id: String,
    tier: Tier,
    note: String,
) -> ApiResult<TierChange> {
    let actor = state.owner.current().await?.actor();
    let key = ModelKey { provider, model_id };
    let change = state
        .core
        .staffing
        .set_tier(&actor, &key, tier, &note)
        .await?;
    changed(
        &state,
        &actor,
        "staffing.tier.set",
        format!("The tier of {} was changed", key.model_id),
        json!({ "model": key, "tier": tier, "note": note }),
    )
    .await;
    Ok(change)
}

#[tauri::command]
pub async fn staffing_tier_history(
    state: State<'_, AppState>,
    provider: String,
    model_id: String,
) -> ApiResult<Vec<TierChange>> {
    let key = ModelKey { provider, model_id };
    Ok(state.core.staffing.tier_history(&key).await?)
}

#[tauri::command]
pub async fn staffing_suggest_tiers(_state: State<'_, AppState>) -> ApiResult<Value> {
    Err(ApiError::not_connected(POOL))
}

#[tauri::command]
pub async fn staffing_get_requirements(state: State<'_, AppState>) -> ApiResult<Requirements> {
    Ok(state.core.staffing.requirements().await?)
}

#[tauri::command]
pub async fn staffing_set_requirements(
    state: State<'_, AppState>,
    reqs: Requirements,
) -> ApiResult<Requirements> {
    let actor = state.owner.current().await?.actor();
    state.core.staffing.set_requirements(&actor, &reqs).await?;
    changed(
        &state,
        &actor,
        "staffing.requirements.set",
        "Position requirements were changed".into(),
        json!({ "requirements": reqs }),
    )
    .await;
    Ok(state.core.staffing.requirements().await?)
}

#[tauri::command]
pub async fn staffing_get_family_hints(state: State<'_, AppState>) -> ApiResult<Vec<FamilyHint>> {
    Ok(state.core.staffing.family_hints().await?)
}

#[tauri::command]
pub async fn staffing_set_family_hints(
    state: State<'_, AppState>,
    hints: Vec<FamilyHint>,
) -> ApiResult<Vec<FamilyHint>> {
    let actor = state.owner.current().await?.actor();
    state.core.staffing.set_family_hints(&actor, &hints).await?;
    changed(
        &state,
        &actor,
        "staffing.family_hints.set",
        "Model family hints were changed".into(),
        json!({ "hints": hints }),
    )
    .await;
    Ok(state.core.staffing.family_hints().await?)
}

#[tauri::command]
pub async fn staffing_get_suggest_rules(state: State<'_, AppState>) -> ApiResult<SuggestRules> {
    Ok(state.core.staffing.suggest_rules().await?)
}

#[tauri::command]
pub async fn staffing_set_suggest_rules(
    state: State<'_, AppState>,
    rules: SuggestRules,
) -> ApiResult<SuggestRules> {
    let actor = state.owner.current().await?.actor();
    state
        .core
        .staffing
        .set_suggest_rules(&actor, &rules)
        .await?;
    changed(
        &state,
        &actor,
        "staffing.suggest_rules.set",
        "Tier suggestion rules were changed".into(),
        json!({ "rules": rules }),
    )
    .await;
    Ok(state.core.staffing.suggest_rules().await?)
}

/// Let one employee use an unrated model. Audited.
#[tauri::command]
pub async fn staffing_grant_override(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
    provider: String,
    model_id: String,
    reason: String,
) -> ApiResult<UnratedOverride> {
    let actor = state.owner.current().await?.actor();
    let key = ModelKey { provider, model_id };
    let granted = state
        .core
        .staffing
        .grant_override(&actor, employee_id, &key, &reason)
        .await?;
    changed(
        &state,
        &actor,
        "staffing.override.grant",
        format!(
            "An unrated model ({}) was allowed for one employee",
            key.model_id
        ),
        json!({ "employee_id": employee_id, "model": key, "reason": reason }),
    )
    .await;
    Ok(granted)
}

#[tauri::command]
pub async fn staffing_revoke_override(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
    override_id: String,
    reason: String,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    state
        .core
        .staffing
        .revoke_override(&actor, employee_id, &override_id, &reason)
        .await?;
    changed(
        &state,
        &actor,
        "staffing.override.revoke",
        "An unrated-model override was revoked".into(),
        json!({ "employee_id": employee_id, "override_id": override_id, "reason": reason }),
    )
    .await;
    Ok(())
}

#[tauri::command]
pub async fn staffing_list_overrides(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
) -> ApiResult<Vec<UnratedOverride>> {
    Ok(state.core.staffing.overrides_of(employee_id).await?)
}

#[tauri::command]
pub async fn staffing_connected_pool(_state: State<'_, AppState>) -> ApiResult<Value> {
    Err(ApiError::not_connected(POOL))
}

#[tauri::command]
pub async fn staffing_check_draft_chain(
    _state: State<'_, AppState>,
    _position: Value,
    _chain: Value,
) -> ApiResult<Value> {
    Err(ApiError::not_connected(POOL))
}

#[tauri::command]
pub async fn staffing_propose_draft_chain(
    _state: State<'_, AppState>,
    _position: Value,
    _boss: Value,
) -> ApiResult<Value> {
    Err(ApiError::not_connected(POOL))
}

#[tauri::command]
pub async fn staffing_get_boss_setup(
    state: State<'_, AppState>,
    company_id: CompanyId,
) -> ApiResult<BossSetupMode> {
    Ok(state.core.staffing.boss_setup_mode(company_id).await?)
}

#[tauri::command]
pub async fn staffing_set_boss_setup(
    state: State<'_, AppState>,
    company_id: CompanyId,
    mode: BossSetupMode,
) -> ApiResult<BossSetupMode> {
    let actor = state.owner.current().await?.actor();
    state
        .core
        .staffing
        .set_boss_setup_mode(&actor, company_id, mode)
        .await?;
    changed(
        &state,
        &actor,
        "staffing.boss_setup.set",
        "How the boss sets up hires' models was changed".into(),
        json!({ "company_id": company_id, "mode": mode }),
    )
    .await;
    Ok(state.core.staffing.boss_setup_mode(company_id).await?)
}

#[tauri::command]
pub async fn staffing_list_boss_proposals(
    state: State<'_, AppState>,
    company_id: CompanyId,
) -> ApiResult<Vec<BossProposal>> {
    Ok(state.core.staffing.boss_proposals(company_id).await?)
}

#[tauri::command]
pub async fn staffing_decide_boss_proposal(
    _state: State<'_, AppState>,
    _proposal_id: String,
    _approve: bool,
    _note: String,
) -> ApiResult<Value> {
    Err(ApiError::not_connected(POOL))
}

#[tauri::command]
pub async fn staffing_reset_boss_retries(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    state
        .core
        .staffing
        .reset_boss_retries(&actor, employee_id)
        .await?;
    changed(
        &state,
        &actor,
        "staffing.boss_retries.reset",
        "A boss may try setting up a hire's models again".into(),
        json!({ "employee_id": employee_id }),
    )
    .await;
    Ok(())
}

#[tauri::command]
pub async fn company_create_with_boss(
    _state: State<'_, AppState>,
    _request: Value,
) -> ApiResult<Value> {
    Err(ApiError::not_connected(
        "Creating a company with the wizard",
    ))
}
