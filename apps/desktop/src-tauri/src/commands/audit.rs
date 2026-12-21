//! The security audit trail: filtered pages (reading is authorised as the
//! signed-in human) and the result of verifying the chain.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::AuditIntegrity;
use aai_security::Action;
use aai_security::{AuditPage, AuditQuery};
use tauri::State;

#[tauri::command]
pub async fn audit_list(state: State<'_, AppState>, query: AuditQuery) -> ApiResult<AuditPage> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.audit_page(&actor, &query).await?)
}

/// The verification done at startup (or the latest re-check). Waits for the
/// startup one, so the window never takes "still checking" for "no problem".
#[tauri::command]
pub async fn audit_integrity(state: State<'_, AppState>) -> ApiResult<Option<AuditIntegrity>> {
    let core = state.app_action(Action::AuditView).await?;
    state.startup_audit.finished().await;
    Ok(core.audit_integrity())
}

/// Verify the whole chain again now.
#[tauri::command]
pub async fn audit_verify(state: State<'_, AppState>) -> ApiResult<AuditIntegrity> {
    Ok(state
        .app_action(Action::AuditView)
        .await?
        .verify_audit_trail()
        .await)
}
