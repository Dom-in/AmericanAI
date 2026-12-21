use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::emergency_stop::StopEngaged;
use serde::Serialize;
use tauri::State;

#[derive(Debug, Serialize)]
pub struct EmergencyStopState {
    pub engaged: bool,
    /// False: the stop holds now but could not be saved yet, so it may not
    /// survive a restart. The app keeps trying.
    pub saved: bool,
    /// Chat turns generating right now.
    pub active_turns: usize,
}

#[tauri::command]
pub fn emergency_stop_get(state: State<'_, AppState>) -> EmergencyStopState {
    stop_state(&state)
}

fn stop_state(state: &AppState) -> EmergencyStopState {
    EmergencyStopState {
        engaged: state.core.is_stopped(),
        saved: state.core.is_stop_saved(),
        active_turns: state.core.active_turns(),
    }
}

/// Engage or release the global emergency stop. Engaging halts running turns
/// and blocks new model activity until released; the state survives restarts.
#[tauri::command]
pub async fn emergency_stop_set(
    state: State<'_, AppState>,
    engaged: bool,
) -> ApiResult<EmergencyStopState> {
    if engaged {
        // The answer below carries whether it was saved.
        let _ = engage_stop(&state, "engaged from the desktop app").await;
    } else {
        // Releasing is a human decision and is audited.
        let actor = state.owner.current().await?.actor();
        state
            .core
            .security
            .require_and_record(
                &actor,
                aai_security::Action::EmergencyResume,
                &aai_security::Resource::App,
                serde_json::json!({}),
            )
            .await
            .map_err(aai_core::CoreError::from)?;
        state.core.set_emergency_stop(false).await?;
        state.presence.update_state(|s| s.stopped = false);
    }
    Ok(stop_state(&state))
}

/// Engage the emergency stop. Stopping is never blocked: engage first, then
/// put it on record with `how` (the window or the tray menu). The result says
/// whether the stop was saved; it is in force either way.
pub(crate) async fn engage_stop(state: &AppState, how: &'static str) -> StopEngaged {
    let stop = state.core.engage_emergency_stop().await;
    state.presence.update_state(|s| s.stopped = true);
    // No signed-in owner (locked, or not set up yet) must not block the
    // stop: it is then recorded without a session, and the reason is logged.
    let session = match state.owner.current().await {
        Ok(session) => Some(session),
        Err(e) => {
            tracing::warn!(error = %e, "emergency stop engaged without an owner session");
            None
        }
    };
    state.core.record_emergency_stop(session, how.into()).await;
    stop
}

#[derive(Debug, Serialize)]
pub struct SystemInfo {
    pub app_version: &'static str,
    pub tauri_version: &'static str,
    pub os: &'static str,
    pub arch: &'static str,
    pub data_dir: String,
    pub log_dir: String,
    pub database_path: String,
    /// Database file plus its write-ahead log, in bytes.
    pub database_size_bytes: u64,
    /// Where API keys are kept. They are never written to the database.
    pub credential_store: &'static str,
    pub debug_build: bool,
}

#[tauri::command]
pub fn system_info(state: State<'_, AppState>) -> SystemInfo {
    let db = state.data_dir.join("americanai.db");
    let size_of = |suffix: &str| {
        let mut p = db.clone().into_os_string();
        p.push(suffix);
        std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)
    };
    SystemInfo {
        app_version: env!("CARGO_PKG_VERSION"),
        tauri_version: tauri::VERSION,
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        data_dir: state.data_dir.display().to_string(),
        log_dir: state.log_dir.display().to_string(),
        database_path: db.display().to_string(),
        database_size_bytes: size_of("") + size_of("-wal"),
        credential_store: if cfg!(windows) {
            "Windows Credential Manager"
        } else if cfg!(target_os = "macos") {
            "macOS Keychain"
        } else {
            "Secret Service"
        },
        debug_build: cfg!(debug_assertions),
    }
}
