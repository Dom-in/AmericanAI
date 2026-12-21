//! The recovery window: opened instead of the app after repeated failed
//! starts (or with `--recovery`). The database stays closed and no
//! [`crate::state::AppState`] exists, so no app command can do anything.
//!
//! The window has its own page (`recovery.html`), label and capability file
//! (`capabilities/recovery.json`): it reaches the commands in
//! `recovery-commands.list` and nothing else, and the main window reaches
//! none of them.

pub mod commands;

use aai_app::recovery::restore::OfflineRestore;
use aai_app::recovery::starts::{RECOVERY_ARG, Starts};
use aai_core::CoreResult;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};
use tracing_appender::non_blocking::WorkerGuard;

const WINDOW_LABEL: &str = "recovery";
const MAIN_LABEL: &str = "main";

/// Where the recovery commands look. Managed only while recovering.
pub struct RecoveryState {
    data_dir: PathBuf,
    log_dir: PathBuf,
    /// Opened at the first restore, not before: it reads the credential store.
    restore: OnceLock<OfflineRestore>,
}

impl RecoveryState {
    pub fn new(data_dir: PathBuf, log_dir: PathBuf) -> Self {
        Self {
            data_dir,
            log_dir,
            restore: OnceLock::new(),
        }
    }

    /// One instance for the whole session, because it holds the plans that
    /// the one-time tokens belong to.
    fn restore(&self) -> CoreResult<&OfflineRestore> {
        if let Some(open) = self.restore.get() {
            return Ok(open);
        }
        let opened = OfflineRestore::open(&self.data_dir, aai_app::credential_store())?;
        Ok(self.restore.get_or_init(|| opened))
    }
}

/// Decide how this start goes and count it.
pub fn begin(data_dir: &Path) -> Starts {
    let asked = std::env::args_os().any(|a| a == RECOVERY_ARG);
    let starts = Starts::begin(data_dir, asked);
    tracing::info!(mode = ?starts.mode(), unfinished_starts = starts.failed(), "start mode");
    starts
}

/// Open the recovery window and nothing else.
pub fn open(
    app: &mut tauri::App,
    starts: Starts,
    state: RecoveryState,
    log_guard: WorkerGuard,
) -> Result<(), Box<dyn std::error::Error>> {
    app.manage(starts);
    app.manage(state);
    app.manage(log_guard);
    // Ordinary window borders: it can be moved and closed even if its page fails to load.
    let config = app.config().clone();
    let window =
        WebviewWindowBuilder::new(app, WINDOW_LABEL, WebviewUrl::App("recovery.html".into()));
    let window = crate::external_links::guard(window, &config)
        .title("AmericanAI")
        .inner_size(760.0, 780.0)
        .min_inner_size(480.0, 480.0)
        .center();
    #[cfg(feature = "test-profile")]
    let window = crate::test_profile::mark(window);
    window.build()?;
    tracing::warn!("opened the recovery window instead of the app");
    Ok(())
}

/// A second start while the recovery window is open brings it to the front.
/// False when it is not open.
pub fn show_window(app: &tauri::AppHandle) -> bool {
    let Some(window) = app.get_webview_window(WINDOW_LABEL) else {
        return false;
    };
    if let Err(e) = window.unminimize().and_then(|()| window.set_focus()) {
        tracing::error!(error = %e, "the recovery window could not be brought to the front");
    }
    true
}

/// The app's own window, as configured in `tauri.conf.json` (`create: false`
/// there, so that it does not flash up before the recovery window).
pub fn open_main_window(app: &tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let config = app
        .config()
        .app
        .windows
        .iter()
        .find(|w| w.label == MAIN_LABEL)
        .ok_or("tauri.conf.json does not describe the main window")?;
    let window = WebviewWindowBuilder::from_config(app.handle(), config)?;
    let window = crate::external_links::guard(window, app.config());
    #[cfg(feature = "test-profile")]
    let window = crate::test_profile::mark(window);
    window.build()?;
    Ok(())
}

/// Put the saved appearance and navigation choices back to the defaults when
/// the owner asked for it in the recovery window. The choice about update
/// checks and the last version seen in "What's new" are not layout and stay.
pub async fn apply_layout_reset(starts: &Starts, core: &aai_app::AppCore) {
    if !starts.layout_reset_asked() {
        return;
    }
    let reset = async {
        let kept = core.preferences().await?;
        core.set_preferences(aai_app::Preferences {
            auto_check_updates: kept.auto_check_updates,
            last_seen_version: kept.last_seen_version,
            ..Default::default()
        })
        .await
    };
    if let Err(e) = reset.await {
        tracing::error!(error = %e, "the layout could not be reset; it is tried again at the next start");
        return;
    }
    tracing::info!("the layout was reset as asked in the recovery window");
    if let Err(e) = starts.set_layout_reset(false) {
        tracing::warn!(error = %e, "the layout reset could not be marked as done");
    }
}

/// Write the audit entry of a restore made in the recovery window. It stays
/// due until it has been written.
pub async fn audit_restore(starts: &Starts, core: &aai_app::AppCore) {
    if let Some(id) = starts.unaudited_undo() {
        match core.audit_offline_undo(&id).await {
            Ok(()) => {
                if let Err(e) = starts.set_unaudited_undo(None) {
                    tracing::warn!(error = %e, "the audit entry of the undo could not be marked as written; it is written again at the next start");
                }
            }
            Err(e) => {
                tracing::error!(error = %e, restore = %id, "the undone restore could not be recorded in the audit trail; it is tried again at the next start");
            }
        }
    }
    let Some(id) = starts.unaudited_restore() else {
        return;
    };
    match core.audit_offline_restore(&id).await {
        Ok(true) => {
            if let Err(e) = starts.set_unaudited_restore(None) {
                tracing::warn!(error = %e, "the audit entry of the restore could not be marked as written; it is written again at the next start");
            }
        }
        Ok(false) => {
            tracing::warn!(restore = %id, "the restore prepared in the recovery window has not been applied; no audit entry yet");
        }
        Err(e) => {
            tracing::error!(error = %e, restore = %id, "the restore could not be recorded in the audit trail; it is tried again at the next start");
        }
    }
}

#[cfg(test)]
mod tests {
    fn listed(text: &str) -> Vec<&str> {
        text.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .collect()
    }

    /// The recovery window reaches its own commands and no app command, and
    /// the main window reaches no recovery command.
    #[test]
    fn the_recovery_window_is_granted_only_its_own_commands() {
        let own = listed(include_str!("../../recovery-commands.list"));
        let capability: serde_json::Value =
            serde_json::from_str(include_str!("../../capabilities/recovery.json")).unwrap();
        assert_eq!(
            capability["windows"],
            serde_json::json!([super::WINDOW_LABEL])
        );
        let granted: Vec<String> = capability["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                p.as_str()
                    .unwrap()
                    .trim_start_matches("allow-")
                    .replace('-', "_")
            })
            .collect();
        assert_eq!(granted, own);

        let app = listed(include_str!("../../commands.list"));
        let handler = include_str!("../lib.rs");
        for command in &own {
            assert!(!app.contains(command), "{command} is also an app command");
            assert!(
                handler.contains(&format!("recovery::commands::{command},")),
                "{command} is not registered"
            );
        }
    }

    #[test]
    fn both_capabilities_are_active_and_the_main_window_is_opened_by_us() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();
        assert_eq!(
            config["app"]["security"]["capabilities"],
            serde_json::json!(["default", "recovery"])
        );
        let windows = config["app"]["windows"].as_array().unwrap();
        assert_eq!(windows.len(), 1);
        assert_eq!(windows[0]["label"], super::MAIN_LABEL);
        assert_eq!(windows[0]["create"], false);
    }
}
