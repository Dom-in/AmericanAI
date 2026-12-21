//! Helper apps (aai-projectkit helper via `aai_app::helper_apps`): Claude
//! Code, Codex CLI, Git and the project tools, installed or updated only when
//! the signed-in owner agreed to the exact command shown. The webview sends
//! ids and that agreement, never a command or an address. Reading needs a
//! signed-in person too.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::helper_apps::{HelperAction, HelperAppView, HelperJob, HelperPage};
use tauri::State;

/// The apps as they are on this computer. Asks the network nothing.
#[tauri::command]
pub async fn helper_apps_list(state: State<'_, AppState>) -> ApiResult<Vec<HelperAppView>> {
    state.signed_in().await?;
    Ok(state.core.helper_apps.list().await)
}

/// Looks up which versions are published. Installs nothing.
#[tauri::command]
pub async fn helper_apps_check(state: State<'_, AppState>) -> ApiResult<Vec<HelperAppView>> {
    state.signed_in().await?;
    Ok(state.core.helper_apps.check_updates().await)
}

#[tauri::command]
pub async fn helper_app_job(
    state: State<'_, AppState>,
    app_id: String,
) -> ApiResult<Option<HelperJob>> {
    state.signed_in().await?;
    Ok(state
        .core
        .helper_apps
        .job(&app_id)
        .map_err(aai_core::CoreError::from)?)
}

#[tauri::command]
pub async fn helper_app_start(
    state: State<'_, AppState>,
    app_id: String,
    action: HelperAction,
    consent: String,
) -> ApiResult<HelperJob> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .helper_app_start(&actor, &app_id, action, &consent)
        .await?)
}

#[tauri::command]
pub async fn helper_app_cancel(state: State<'_, AppState>, job_id: String) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.helper_app_cancel(&actor, &job_id).await?)
}

#[tauri::command]
pub async fn helper_app_open_page(
    state: State<'_, AppState>,
    app_id: String,
    page: HelperPage,
) -> ApiResult<()> {
    // Only a signed-in person opens pages from the card.
    state.signed_in().await?;
    Ok(state.core.helper_app_open_page(&app_id, page)?)
}
