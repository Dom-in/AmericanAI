//! The Bridge Network page (`aai_app::bridge`): linking the owner's own
//! computers. Every change needs the signed-in person and is authorised and
//! audited in the core. The pairing code is returned once and never logged.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::bridge::{BridgePermission, BridgeStatus, JoinOutcome, PairingCode};
use aai_core::id::DeviceId;
use aai_security::Action;
use std::net::Ipv4Addr;
use tauri::State;

#[tauri::command]
pub async fn bridge_status(state: State<'_, AppState>) -> ApiResult<BridgeStatus> {
    let core = state.app_action(Action::DeviceView).await?;
    Ok(core.bridge_status().await?)
}

#[tauri::command]
pub async fn bridge_accept_computers(state: State<'_, AppState>, ip: Ipv4Addr) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.bridge_accept_computers(&actor, ip).await?)
}

#[tauri::command]
pub async fn bridge_set_on(state: State<'_, AppState>, on: bool) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.bridge_set_on(&actor, on).await?)
}

#[tauri::command]
pub async fn bridge_new_code(state: State<'_, AppState>) -> ApiResult<PairingCode> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.bridge_new_code(&actor).await?)
}

#[tauri::command]
pub async fn bridge_cancel_code(state: State<'_, AppState>) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.bridge_cancel_code(&actor).await?)
}

#[tauri::command]
pub async fn bridge_join(state: State<'_, AppState>, code: String) -> ApiResult<JoinOutcome> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.bridge_join(&actor, &code).await?)
}

#[tauri::command]
pub async fn bridge_confirm(state: State<'_, AppState>, id: DeviceId) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.bridge_confirm(&actor, id).await?)
}

#[tauri::command]
pub async fn bridge_set_permission(
    state: State<'_, AppState>,
    id: DeviceId,
    permission: BridgePermission,
    allowed: bool,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .bridge_set_permission(&actor, id, permission, allowed)
        .await?)
}

#[tauri::command]
pub async fn bridge_set_main_address(state: State<'_, AppState>, address: String) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.bridge_set_main_address(&actor, &address).await?)
}

#[tauri::command]
pub async fn bridge_remove(state: State<'_, AppState>, id: DeviceId) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.bridge_remove(&actor, id).await?)
}

#[tauri::command]
pub async fn bridge_start_over(state: State<'_, AppState>) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.bridge_start_over(&actor).await?)
}
