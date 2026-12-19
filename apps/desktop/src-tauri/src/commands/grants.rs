//! Scoped approval grants (aai-security grants). The grant policy authorises
//! and audits every change itself from the signed-in session's actor.
//!
//! Creating a grant from a held tool call ("Allow for this run", "Always
//! allow") is not connected yet: it needs the held call's scope from the tool
//! registry, which Batch D builds in aai-app (§2.5, §3.7).

use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{Event, EventKind};
use aai_security::grants::{Grant, GrantId, HARD_REFUSED};
use serde::Serialize;
use serde_json::{Value, json};
use tauri::State;

const FROM_APPROVAL: &str = "Turning an approval into a grant";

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

#[tauri::command]
pub async fn grant_allow_for_run(
    _state: State<'_, AppState>,
    _approval_id: String,
    _note: Option<String>,
) -> ApiResult<Value> {
    Err(ApiError::not_connected(FROM_APPROVAL))
}

#[tauri::command]
pub async fn grant_create_standing(
    _state: State<'_, AppState>,
    _approval_id: String,
    _scope: Value,
    _days: Option<u32>,
    _note: Option<String>,
) -> ApiResult<Value> {
    Err(ApiError::not_connected(FROM_APPROVAL))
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
pub async fn grants_hard_refused(_state: State<'_, AppState>) -> ApiResult<Vec<HardRefusalView>> {
    Ok(HARD_REFUSED
        .iter()
        .map(|r| HardRefusalView {
            id: r.id,
            description: r.description,
        })
        .collect())
}
