//! Settings → Updates. Thin wrappers over [`crate::updater`].

use crate::error::ApiResult;
use crate::state::AppState;
use crate::updater::{
    self, CheckResult, DownloadOutcome, DownloadProgress, UpdateStatus, UpdaterState,
};
use tauri::ipc::Channel;
use tauri::{AppHandle, State};

#[tauri::command]
pub async fn update_status(
    app: AppHandle,
    updates: State<'_, UpdaterState>,
) -> ApiResult<UpdateStatus> {
    Ok(updater::status(&app, &updates).await)
}

#[tauri::command]
pub async fn update_check(
    app: AppHandle,
    updates: State<'_, UpdaterState>,
) -> ApiResult<CheckResult> {
    updater::check(&app, &updates).await
}

#[tauri::command]
pub async fn update_download(
    app: AppHandle,
    updates: State<'_, UpdaterState>,
    on_progress: Channel<DownloadProgress>,
) -> ApiResult<DownloadOutcome> {
    updater::download(&app, &updates, |p| {
        let _ = on_progress.send(p);
    })
    .await
}

/// Closes the app and runs the verified installer, which restarts it.
/// Automations and MCP servers are stopped first, as on a normal exit.
#[tauri::command]
pub async fn update_install(
    updates: State<'_, UpdaterState>,
    state: State<'_, AppState>,
) -> ApiResult<()> {
    // Replacing the app is a settings-level decision by the signed-in owner.
    let actor = state.owner.current().await?.actor();
    state
        .core
        .security
        .require_and_record(
            &actor,
            aai_security::Action::SettingsChange,
            &aai_security::Resource::App,
            serde_json::json!({ "update_install": updates.pending_version().await }),
        )
        .await
        .map_err(aai_core::CoreError::from)?;
    updater::install(&updates, async {
        state.stop_automation().await;
        state.core.shutdown_mcp().await;
    })
    .await
}
