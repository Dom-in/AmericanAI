//! Settings → Updates. Thin wrappers over [`crate::updater`].

use crate::error::ApiResult;
use crate::state::AppState;
use crate::updater::{
    self, CheckResult, DownloadOutcome, DownloadProgress, UpdateStatus, UpdaterState,
};
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, State};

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
/// `without_check`: the owner chose to go on although the release could not be
/// asked again (`update.recheck_failed`).
#[tauri::command]
pub async fn update_install(
    app: AppHandle,
    updates: State<'_, UpdaterState>,
    state: State<'_, AppState>,
    without_check: bool,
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
            serde_json::json!({
                "update_install": updates.pending_version().await,
                "without_check": without_check,
            }),
        )
        .await
        .map_err(aai_core::CoreError::from)?;
    updater::install(&app, &updates, without_check, async {
        state.stop_automation().await;
        state.core.shutdown_mcp().await;
    })
    .await
}

/// Wait after startup before the automatic check, so it never competes with
/// opening the app.
const STARTUP_CHECK_DELAY: std::time::Duration = std::time::Duration::from_secs(20);

/// The automatic check chosen in first-run setup (`Preferences::auto_check_updates`).
/// It only looks for a newer signed release; downloading and installing stay
/// the owner's decision in Settings > Updates. Skipped when the build has no
/// update settings, and when the owner never chose or chose "no".
pub fn spawn_startup_check(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(STARTUP_CHECK_DELAY).await;
        let (Some(state), Some(updates)) =
            (app.try_state::<AppState>(), app.try_state::<UpdaterState>())
        else {
            return;
        };
        let wanted = match state.core.preferences().await {
            Ok(p) => p.auto_check_updates == Some(true),
            Err(e) => {
                tracing::warn!(error = %e, "preferences could not be read; no automatic update check");
                false
            }
        };
        if !wanted || updater::settings(&app).problem().is_some() {
            return;
        }
        match updater::check(&app, &updates).await {
            Ok(r) => {
                tracing::info!(available = ?r.update.map(|u| u.version), "automatic update check finished")
            }
            Err(e) => tracing::warn!(error = %e, "automatic update check failed"),
        }
    });
}
