//! Backups and restore. Creating a backup and staging a restore are human
//! actions: they run as the signed-in owner's session, which the security
//! service authorises and records.

use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use aai_app::{BackupEntry, BackupStatus, ExportedBackup};
use aai_backup::{BackupRecord, BackupReport, RestorePlan, StagedRestore};
use aai_core::CoreError;
use aai_security::Action;
use std::path::PathBuf;
use tauri::State;

#[tauri::command]
pub async fn backup_status(state: State<'_, AppState>) -> ApiResult<BackupStatus> {
    Ok(state
        .app_action(Action::BackupCreate)
        .await?
        .backup_status()?)
}

#[tauri::command]
pub async fn backups_list(state: State<'_, AppState>) -> ApiResult<Vec<BackupEntry>> {
    Ok(state
        .app_action(Action::BackupCreate)
        .await?
        .backups_list()?)
}

/// Recent attempts, including failed and cancelled ones.
#[tauri::command]
pub async fn backup_history(
    state: State<'_, AppState>,
    limit: i64,
) -> ApiResult<Vec<BackupRecord>> {
    Ok(state
        .app_action(Action::BackupCreate)
        .await?
        .backup_history(limit)
        .await?)
}

/// Back up now. `passphrase` (optional) encrypts the archive; it is used for
/// this call only and stored nowhere.
#[tauri::command]
pub async fn backup_create(
    state: State<'_, AppState>,
    passphrase: Option<String>,
) -> ApiResult<BackupReport> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.backup_create(&actor, passphrase).await?)
}

/// Cancel the running backup operation; `false` when none was running.
#[tauri::command]
pub async fn backup_cancel(state: State<'_, AppState>) -> ApiResult<bool> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.backup_cancel(&actor).await?)
}

#[tauri::command]
pub async fn backup_export(
    state: State<'_, AppState>,
    path: PathBuf,
    destination: PathBuf,
) -> ApiResult<ExportedBackup> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .backup_export(&actor, &path, &destination)
        .await?)
}

/// Restore step 1: verify the archive and describe what would be replaced.
#[tauri::command]
pub async fn restore_plan(
    state: State<'_, AppState>,
    path: PathBuf,
    passphrase: Option<String>,
) -> ApiResult<RestorePlan> {
    Ok(state
        .app_action(Action::BackupCreate)
        .await?
        .restore_plan(&path, passphrase)
        .await?)
}

/// Restore step 2: with the plan's token, keep a safety backup and stage the restore.
#[tauri::command]
pub async fn restore_stage(
    state: State<'_, AppState>,
    confirmation_token: String,
    passphrase: Option<String>,
    allow_without_safety_backup: bool,
) -> ApiResult<StagedRestore> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .restore_stage(
            &actor,
            &confirmation_token,
            passphrase,
            allow_without_safety_backup,
        )
        .await?)
}

#[tauri::command]
pub async fn restore_cancel_staged(state: State<'_, AppState>) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.restore_cancel_staged(&actor).await?)
}

/// Delete the data the restore applied at this start replaced.
#[tauri::command]
pub async fn restore_discard_previous(state: State<'_, AppState>) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.restore_discard_previous(&actor).await?)
}

/// Restore step 3: restart so the staged restore is applied before the
/// database opens. Refused when nothing is staged.
#[tauri::command]
pub async fn restore_restart(app: tauri::AppHandle, state: State<'_, AppState>) -> ApiResult<()> {
    // The same authority as staging the restore.
    let core = state.app_action(Action::BackupRestore).await?;
    if !core.restore_pending()? {
        return Err(ApiError::from(CoreError::Invalid(
            "no restore is staged; there is nothing to apply".into(),
        )));
    }
    tracing::warn!("restarting to apply the staged restore");
    // Let go of the database now so the new process can replace it without waiting.
    state.stop_automation().await;
    state.core.db.close().await;
    app.restart()
}
