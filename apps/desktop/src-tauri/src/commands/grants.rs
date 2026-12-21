//! Scoped approval grants (aai-security grants). The grant policy authorises
//! and audits every change itself from the signed-in session's actor.
//!
//! A grant is made from a held tool call on the Reviews card ("Allow for this
//! run", "Allow for 24 hours", "Always allow"): the call is approved and run once, then the grant is
//! created for exactly that call (aai-app `grant_choices`).

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::Readable;
use aai_app::grant_choices::{GrantDecision, GrantOptions};
use aai_app::guard_settings::GuardOverview;
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{Event, EventKind};
use aai_security::grants::{Grant, GrantId, HARD_REFUSED};
use aai_tools::ApprovalId;
use serde::Serialize;
use serde_json::json;
use tauri::State;

#[tauri::command]
pub async fn grants_list(
    state: State<'_, AppState>,
    company_id: CompanyId,
    employee_id: Option<EmployeeId>,
    include_inactive: bool,
) -> ApiResult<Vec<Grant>> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .grants
        .list(&actor, company_id, employee_id, include_inactive)
        .await?)
}

/// What the Reviews card may offer for a held call: the gatekeeper's note,
/// whether a run or standing grant is possible, and a suggestion.
#[tauri::command]
pub async fn grant_options(
    state: State<'_, AppState>,
    approval_id: ApprovalId,
) -> ApiResult<GrantOptions> {
    let core = state.reading(Readable::Approval(approval_id)).await?;
    Ok(core.grant_options(approval_id).await?)
}

/// "Allow for this run": approve and run the held call once, then allow
/// exactly this call again in the same run without asking.
#[tauri::command]
pub async fn grant_allow_for_run(
    state: State<'_, AppState>,
    approval_id: ApprovalId,
    note: Option<String>,
) -> ApiResult<GrantDecision> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .grant_allow_for_run(&actor, approval_id, note)
        .await?)
}

/// "Allow for 24 hours": approve and run the held call once, then allow
/// exactly this call again without asking until the grant's end time.
#[tauri::command]
pub async fn grant_allow_for_day(
    state: State<'_, AppState>,
    approval_id: ApprovalId,
    note: Option<String>,
) -> ApiResult<GrantDecision> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .grant_allow_for_day(&actor, approval_id, note)
        .await?)
}

/// "Always allow": approve and run the held call once, then create a
/// standing grant for exactly this call (`days`: 30 by default, at most 90).
#[tauri::command]
pub async fn grant_create_standing(
    state: State<'_, AppState>,
    approval_id: ApprovalId,
    days: Option<u32>,
    note: Option<String>,
) -> ApiResult<GrantDecision> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .grant_create_standing(&actor, approval_id, days, note)
        .await?)
}

#[tauri::command]
pub async fn grant_revoke(
    state: State<'_, AppState>,
    grant_id: GrantId,
    reason: String,
) -> ApiResult<Grant> {
    let actor = state.owner.current().await?.actor();
    let grant = state.core.grants.revoke(&actor, grant_id, &reason).await?;
    state.core.bus.publish(Event::new(
        EventKind::GrantRevoked,
        "An approval grant was revoked",
        json!({ "grant_id": grant_id.to_string() }),
    ));
    Ok(grant)
}

/// Forbid (or allow again) standing grants in a company. Returns the grants
/// that were revoked because of it.
#[tauri::command]
pub async fn grant_set_forbid_standing(
    state: State<'_, AppState>,
    company_id: CompanyId,
    forbid: bool,
    reason: String,
) -> ApiResult<Vec<GrantId>> {
    let actor = state.owner.current().await?.actor();
    let revoked = state
        .core
        .grants
        .set_forbid_standing(&actor, company_id, forbid, &reason)
        .await?;
    if !revoked.is_empty() {
        state.core.bus.publish(Event::new(
            EventKind::GrantRevoked,
            "Standing approval grants were revoked",
            json!({ "company_id": company_id, "grant_ids": revoked.iter().map(|g| g.to_string()).collect::<Vec<_>>() }),
        ));
    }
    Ok(revoked)
}

#[derive(Debug, Clone, Serialize)]
pub struct HardRefusalView {
    pub id: &'static str,
    pub description: &'static str,
}

/// Actions refused at every autonomy level; no grant can allow them.
#[tauri::command]
pub async fn grants_hard_refused(state: State<'_, AppState>) -> ApiResult<Vec<HardRefusalView>> {
    state.signed_in().await?;
    Ok(HARD_REFUSED
        .iter()
        .map(|r| HardRefusalView {
            id: r.id,
            description: r.description,
        })
        .collect())
}

/// The destructive-command guard: always on; its rules, the owner's extra
/// "always ask" patterns and recent holds (aai-app `guard_settings`).
#[tauri::command]
pub async fn guard_overview(state: State<'_, AppState>) -> ApiResult<GuardOverview> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.guard_overview(&actor, 20).await?)
}

/// Replace the extra "always ask" patterns. Only adds asks; the built-in
/// rules cannot be turned off. Authorised and audited in aai-app.
#[tauri::command]
pub async fn guard_set_patterns(
    state: State<'_, AppState>,
    patterns: Vec<String>,
) -> ApiResult<Vec<String>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.set_guard_patterns(&actor, patterns).await?)
}
