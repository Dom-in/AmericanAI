//! Commands of the recovery window. They read files and note choices for the
//! next start; none deletes anything.

use super::RecoveryState;
use crate::error::{ApiError, ApiResult};
use aai_app::BackupEntry;
use aai_app::recovery::starts::{StartMode, Starts};
use aai_app::recovery::{self, LogTail};
use aai_core::CoreError;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tauri::State;

#[derive(Debug, Serialize)]
pub struct RecoveryOverview {
    /// Starts in a row that did not finish; 0 when opened on purpose.
    pub failed_starts: u32,
    pub reason: Option<String>,
    pub app_version: &'static str,
    pub data_dir: PathBuf,
    pub layout_reset_asked: bool,
}

#[tauri::command]
pub fn recovery_overview(
    starts: State<'_, Starts>,
    state: State<'_, RecoveryState>,
) -> RecoveryOverview {
    RecoveryOverview {
        failed_starts: starts.failed(),
        reason: starts.reason(),
        app_version: env!("CARGO_PKG_VERSION"),
        data_dir: state.data_dir.clone(),
        layout_reset_asked: starts.layout_reset_asked(),
    }
}

#[tauri::command]
pub async fn recovery_backups(state: State<'_, RecoveryState>) -> ApiResult<Vec<BackupEntry>> {
    Ok(recovery::backup_files(&state.data_dir)?)
}

#[tauri::command]
pub async fn recovery_log(state: State<'_, RecoveryState>) -> ApiResult<Option<LogTail>> {
    recovery::newest_log(&state.log_dir).map_err(|e| file_error("the log could not be read", &e))
}

/// The folders the window can show. A fixed choice: the page never sends a path.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryFolder {
    Logs,
    Data,
}

#[tauri::command]
pub async fn recovery_open_folder(
    state: State<'_, RecoveryState>,
    folder: RecoveryFolder,
) -> ApiResult<()> {
    show_folder(match folder {
        RecoveryFolder::Logs => &state.log_dir,
        RecoveryFolder::Data => &state.data_dir,
    })
}

/// Restart as the app, normally or without background work.
#[tauri::command]
pub async fn recovery_start(
    app: tauri::AppHandle,
    starts: State<'_, Starts>,
    safe: bool,
) -> ApiResult<()> {
    let mode = if safe {
        StartMode::Safe
    } else {
        StartMode::Normal
    };
    starts
        .choose_next(mode)
        .map_err(|e| file_error("the choice could not be saved", &e))?;
    tracing::warn!(?mode, "restarting from the recovery window");
    app.restart()
}

/// Ask for the default appearance and navigation at the next start.
#[tauri::command]
pub fn recovery_reset_layout(starts: State<'_, Starts>) -> ApiResult<()> {
    starts
        .set_layout_reset(true)
        .map_err(|e| file_error("the choice could not be saved", &e))
}

fn file_error(what: &str, e: &std::io::Error) -> ApiError {
    CoreError::Storage(format!("{what}: {e}")).into()
}

#[cfg(windows)]
fn show_folder(folder: &Path) -> ApiResult<()> {
    let root = std::env::var_os("SystemRoot")
        .ok_or_else(|| CoreError::Internal("SystemRoot is not set".into()))?;
    // Explorer's exit code says nothing useful, so only a failure to start it is reported.
    std::process::Command::new(Path::new(&root).join("explorer.exe"))
        .arg(folder)
        .spawn()
        .map_err(|e| CoreError::Internal(format!("the folder could not be opened: {e}")))?;
    Ok(())
}

#[cfg(not(windows))]
fn show_folder(folder: &Path) -> ApiResult<()> {
    Err(CoreError::Invalid(format!(
        "opening a folder is only supported on Windows; open {} yourself",
        folder.display()
    ))
    .into())
}
