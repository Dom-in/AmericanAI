//! The app's side of the start record: the window reports that it is showing,
//! and a safe start says so and can be left again (see `crate::recovery`).

use crate::error::{ApiError, ApiResult};
use aai_app::recovery::starts::{SETTLE, StartMode, Starts};
use aai_core::CoreError;
use tauri::{Manager, State};

/// The window is showing. The start counts as a good one once the app has
/// also kept running for a while; the answer comes at once.
#[tauri::command]
pub fn startup_ready(app: tauri::AppHandle, starts: State<'_, Starts>) {
    starts.note_ready();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(SETTLE).await;
        if let Some(starts) = app.try_state::<Starts>() {
            starts.note_settled();
        }
    });
}

/// Whether this is a safe start: no automations or other background work.
#[tauri::command]
pub fn safe_mode_active(starts: State<'_, Starts>) -> bool {
    starts.is_safe()
}

/// Restart normally.
#[tauri::command]
pub async fn safe_mode_leave(app: tauri::AppHandle, starts: State<'_, Starts>) -> ApiResult<()> {
    if !starts.is_safe() {
        return Err(CoreError::Invalid("the app is not in safe mode".into()).into());
    }
    starts.choose_next(StartMode::Normal).map_err(|e| {
        ApiError::from(CoreError::Storage(format!(
            "the choice could not be saved: {e}"
        )))
    })?;
    tracing::info!("leaving safe mode");
    app.restart()
}
