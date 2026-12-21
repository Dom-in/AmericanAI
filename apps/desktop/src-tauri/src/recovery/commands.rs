//! Commands of the recovery window. They read files and note choices for the
//! next start; none deletes anything. A restore is only prepared here: the
//! next start applies it and keeps what it replaced.

use super::RecoveryState;
use crate::error::{ApiError, ApiResult};
use aai_app::BackupEntry;
use aai_app::recovery::restore::UnfinishedRestore;
use aai_app::recovery::starts::{StartMode, Starts};
use aai_app::recovery::{self, LogTail};
use aai_backup::{RestorePlan, StagedRestore, UndoneSwap};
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
    /// The last start could not open the database, so backups can be restored here.
    pub can_restore: bool,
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
        can_restore: starts.reason().is_some(),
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

/// Restoring from here is only for a database that could not be opened. In
/// every other case the app's own restore does it, behind the owner's sign-in.
fn require_failed_open(starts: &Starts) -> ApiResult<()> {
    if starts.reason().is_some() {
        return Ok(());
    }
    Err(CoreError::PermissionDenied(
        "the app can still be opened; start safely and restore the backup in Backups".into(),
    )
    .into())
}

/// Restore step 1: verify a listed backup and describe what it would replace.
#[tauri::command]
pub async fn recovery_restore_plan(
    starts: State<'_, Starts>,
    state: State<'_, RecoveryState>,
    path: PathBuf,
    passphrase: Option<String>,
) -> ApiResult<RestorePlan> {
    require_failed_open(&starts)?;
    Ok(state.restore()?.plan(&path, passphrase).await?)
}

/// Restore step 2: with the plan's token, prepare the replacement. It is
/// applied by the next start (`recovery_start`).
#[tauri::command]
pub async fn recovery_restore_stage(
    starts: State<'_, Starts>,
    state: State<'_, RecoveryState>,
    confirmation_token: String,
    passphrase: Option<String>,
    allow_without_safety_backup: bool,
) -> ApiResult<StagedRestore> {
    require_failed_open(&starts)?;
    let staged = state
        .restore()?
        .stage(&confirmation_token, passphrase, allow_without_safety_backup)
        .await?;
    tracing::warn!(restore = %staged.restore_id, safety_backup = ?staged.safety_backup, "a restore was staged from the recovery window");
    if let Err(e) = starts.set_unaudited_restore(Some(&staged.restore_id)) {
        tracing::error!(error = %e, restore = %staged.restore_id, "the restore could not be noted for the audit trail; only this log and the backup log will show it");
    }
    Ok(staged)
}

/// A restore that was being swapped in although it was not staged last, if
/// any. It stops every start until it is undone.
#[tauri::command]
pub async fn recovery_unfinished_restore(
    starts: State<'_, Starts>,
    state: State<'_, RecoveryState>,
) -> ApiResult<Option<UnfinishedRestore>> {
    require_failed_open(&starts)?;
    Ok(state.restore()?.unfinished_restore()?)
}

/// After the owner confirmed, with the token `recovery_unfinished_restore`
/// gave: put back the data that was there before that restore began. Nothing
/// is deleted; the audit entry follows at the next start.
#[tauri::command]
pub async fn recovery_undo_unfinished_restore(
    starts: State<'_, Starts>,
    state: State<'_, RecoveryState>,
    confirmation_token: String,
) -> ApiResult<UndoneSwap> {
    require_failed_open(&starts)?;
    // Noted only after the checks and before data moves, so that a refused
    // undo leaves no note. The entry at the next start says whether it finished.
    let undone = state
        .restore()?
        .undo_unfinished_restore(&confirmation_token, |id| {
            starts.set_unaudited_undo(Some(id)).map_err(|e| {
                CoreError::Storage(format!(
                    "the undo could not be noted for the audit trail: {e}"
                ))
            })
        })?;
    tracing::warn!(restore = %undone.restore_id, kept_as = %undone.kept_as.display(), "an unfinished restore was undone from the recovery window");
    Ok(undone)
}

fn file_error(what: &str, e: &std::io::Error) -> ApiError {
    CoreError::Storage(format!("{what}: {e}")).into()
}

#[cfg(windows)]
pub(crate) fn show_folder(folder: &Path) -> ApiResult<()> {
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
pub(crate) fn show_folder(folder: &Path) -> ApiResult<()> {
    Err(CoreError::Invalid(format!(
        "opening a folder is only supported on Windows; open {} yourself",
        folder.display()
    ))
    .into())
}
