//! Sign-in and the app lock. Passphrases cross once into `aai-security`,
//! which stores only a slow hash; nothing here keeps or logs them.

use crate::error::ApiResult;
use crate::state::{AppState, RecoveryCode, SessionState};
use aai_security::UserId;
use tauri::State;

#[tauri::command]
pub async fn session_state(state: State<'_, AppState>) -> ApiResult<SessionState> {
    state.owner.state().await
}

#[tauri::command]
pub async fn session_unlock(
    state: State<'_, AppState>,
    user_id: Option<UserId>,
    passphrase: String,
) -> ApiResult<()> {
    state.owner.unlock(user_id, passphrase).await
}

/// Forgotten passphrase: the recovery code sets a new one. Returns the next recovery code.
#[tauri::command]
pub async fn session_recover(
    state: State<'_, AppState>,
    user_id: Option<UserId>,
    recovery_code: String,
    new_passphrase: String,
) -> ApiResult<RecoveryCode> {
    state
        .owner
        .recover(user_id, recovery_code, new_passphrase)
        .await
}

/// Lock now (the app lock must be on).
#[tauri::command]
pub async fn session_lock(state: State<'_, AppState>) -> ApiResult<()> {
    state.owner.lock().await
}

#[tauri::command]
pub async fn session_reauthenticate(
    state: State<'_, AppState>,
    passphrase: String,
) -> ApiResult<()> {
    state.owner.reauthenticate(passphrase).await
}

/// Turn the app lock on. Returns the recovery code, shown once.
#[tauri::command]
pub async fn lock_enable(
    state: State<'_, AppState>,
    passphrase: String,
) -> ApiResult<RecoveryCode> {
    state.owner.enable_lock(passphrase).await
}

#[tauri::command]
pub async fn lock_disable(state: State<'_, AppState>, passphrase: String) -> ApiResult<()> {
    state.owner.disable_lock(passphrase).await
}
