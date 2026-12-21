//! Desktop notifications (aai-notify through `aai_app::desktop_notify`).
//! Toasts are raised from Rust; these commands read and change the owner's
//! preferences and report which screen is open.

use crate::desk_notify::NotifyState;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use aai_core::CoreError;
use aai_notify::{DigestStatus, FocusState, NotifyError, NotifyPrefs};
use aai_security::Action;
use tauri::State;

pub(crate) fn api(e: NotifyError) -> ApiError {
    let message = e.to_string();
    match e {
        NotifyError::InvalidPrefs(_) => CoreError::Invalid(message),
        NotifyError::Storage(_) => CoreError::Storage(message),
        NotifyError::Sink(_) => CoreError::Internal(message),
    }
    .into()
}

/// The stored preferences, or why they cannot be read (then toasts are off
/// until they are saved again or reset).
#[tauri::command]
pub async fn notify_prefs_get(
    app: State<'_, AppState>,
    state: State<'_, NotifyState>,
) -> ApiResult<NotifyPrefs> {
    app.signed_in().await?;
    state.notifier.prefs().await.map_err(api)
}

/// Save and apply. `null` resets to the defaults.
#[tauri::command]
pub async fn notify_prefs_set(
    app: State<'_, AppState>,
    state: State<'_, NotifyState>,
    prefs: Option<NotifyPrefs>,
) -> ApiResult<NotifyPrefs> {
    app.app_action(Action::SettingsChange).await?;
    state.notifier.set_prefs(prefs).await.map_err(api)
}

/// The screen the window shows (called on route change). An unknown screen
/// clears it; an id that is not a plain identifier is dropped.
#[tauri::command]
pub async fn notify_focus(
    state: State<'_, NotifyState>,
    screen: String,
    id: Option<String>,
) -> ApiResult<FocusState> {
    let link = aai_app::desktop_notify::focus_link(&screen, id.as_deref());
    state.notifier.set_open(link);
    Ok(state.notifier.focus())
}

/// What the next focus-mode digest holds and when it goes out.
#[tauri::command]
pub async fn notify_digest_status(
    app: State<'_, AppState>,
    state: State<'_, NotifyState>,
) -> ApiResult<DigestStatus> {
    app.signed_in().await?;
    Ok(state.notifier.digest_status())
}

/// Send the digest now. `false` when nothing was waiting.
#[tauri::command]
pub async fn notify_digest_now(
    app: State<'_, AppState>,
    state: State<'_, NotifyState>,
) -> ApiResult<bool> {
    app.signed_in().await?;
    Ok(state.notifier.digest_now())
}

/// Show one test notification, by the same way as every other. Returns
/// whether it was sent with a sound.
#[tauri::command]
pub async fn notify_test(
    app: State<'_, AppState>,
    state: State<'_, NotifyState>,
    title: String,
    body: String,
) -> ApiResult<bool> {
    app.signed_in().await?;
    state.notifier.test(&title, &body).map_err(api)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_keep_their_kind() {
        assert_eq!(api(NotifyError::InvalidPrefs("x".into())).code, "invalid");
        assert_eq!(api(NotifyError::Sink("x".into())).code, "internal");
    }
}
