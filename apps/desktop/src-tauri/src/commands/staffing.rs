//! Staffing (aai-staffing): tiers, requirements, overrides, chains and boss
//! setup over the owner's connected pool (`AppCore::connected_pool`).
//! Reading is open to the webview; every change is made as the signed-in
//! session (the crate authorises it), recorded in the audit trail and
//! announced as `StaffingChanged`. The "New company" wizard's pool, draft
//! checks and create are in `setup`; the block editor's chain commands in
//! `chains`.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::Readable;
use aai_app::change_audit::ChangeRecord;
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{Event, EventKind};
use aai_security::Actor;
use aai_staffing::{
    BossProposal, BossSetupMode, FamilyHint, ModelKey, Requirements, SuggestRules, SuggestionRow,
    Tier, TierAssignment, TierChange, UnratedOverride,
};
use serde_json::{Value, json};
use tauri::State;

mod chains;
mod setup;
pub use chains::*;
pub use setup::*;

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

#[tauri::command]
pub async fn staffing_list_tiers(state: State<'_, AppState>) -> ApiResult<Vec<TierAssignment>> {
    Ok(state.signed_in().await?.staffing.list_tiers().await?)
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
    Ok(state.signed_in().await?.staffing.tier_history(&key).await?)
}

/// A tier suggestion for every connected model; nothing is applied.
#[tauri::command]
pub async fn staffing_suggest_tiers(state: State<'_, AppState>) -> ApiResult<Vec<SuggestionRow>> {
    let pool = state.signed_in().await?.connected_pool().await?;
    let stats = state.core.staffing_review_stats().await?;
    Ok(state.core.staffing.suggest_tiers(&pool, &stats).await?)
}

#[tauri::command]
pub async fn staffing_get_requirements(state: State<'_, AppState>) -> ApiResult<Requirements> {
    Ok(state.signed_in().await?.staffing.requirements().await?)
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
    Ok(state.signed_in().await?.staffing.family_hints().await?)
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
    Ok(state.signed_in().await?.staffing.suggest_rules().await?)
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
            "A model staffing warned about ({}) was allowed for one employee",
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
    Ok(state
        .reading(Readable::Employee(employee_id))
        .await?
        .staffing
        .overrides_of(employee_id)
        .await?)
}

#[tauri::command]
pub async fn staffing_get_boss_setup(
    state: State<'_, AppState>,
    company_id: CompanyId,
) -> ApiResult<BossSetupMode> {
    Ok(state
        .reading(Readable::Company(company_id))
        .await?
        .staffing
        .boss_setup_mode(company_id)
        .await?)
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
    Ok(state
        .reading(Readable::Company(company_id))
        .await?
        .staffing
        .boss_proposals(company_id)
        .await?)
}

/// Approve or decline a boss's proposed model set-up for a hire.
#[tauri::command]
pub async fn staffing_decide_boss_proposal(
    state: State<'_, AppState>,
    proposal_id: String,
    approve: bool,
    note: String,
) -> ApiResult<BossProposal> {
    let actor = state.owner.current().await?.actor();
    let pool = state.core.connected_pool().await?;
    let decided = state
        .core
        .staffing
        .decide_boss_proposal(&actor, &proposal_id, approve, &note, &pool)
        .await?;
    changed(
        &state,
        &actor,
        if approve {
            "staffing.boss_proposal.approve"
        } else {
            "staffing.boss_proposal.decline"
        },
        if approve {
            "A boss's model set-up for a hire was approved".into()
        } else {
            "A boss's model set-up for a hire was declined".into()
        },
        json!({ "proposal_id": proposal_id, "note": note }),
    )
    .await;
    Ok(decided)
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
