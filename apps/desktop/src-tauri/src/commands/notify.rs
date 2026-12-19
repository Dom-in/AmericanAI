//! Desktop notifications (aai-notify through `aai_app::desktop_notify`).
//! Toasts are raised from Rust; these commands read and change the owner's
//! preferences and report which screen is open.

use crate::desk_notify::NotifyState;
use crate::error::{ApiError, ApiResult};
use aai_core::CoreError;
use aai_notify::{FocusState, NotifyError, NotifyPrefs};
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
pub async fn notify_prefs_get(state: State<'_, NotifyState>) -> ApiResult<NotifyPrefs> {
    state.notifier.prefs().await.map_err(api)
}

/// Save and apply. `null` resets to the defaults.
#[tauri::command]
pub async fn notify_prefs_set(
    state: State<'_, NotifyState>,
    prefs: Option<NotifyPrefs>,
) -> ApiResult<NotifyPrefs> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_keep_their_kind() {
        assert_eq!(api(NotifyError::InvalidPrefs("x".into())).code, "invalid");
        assert_eq!(api(NotifyError::Sink("x".into())).code, "internal");
    }
}
