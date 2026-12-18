use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::Preferences;
use tauri::State;

#[tauri::command]
pub async fn settings_get(state: State<'_, AppState>) -> ApiResult<Preferences> {
    Ok(state.core.preferences().await?)
}

/// Returns the preferences as stored (pins are normalised).
#[tauri::command]
pub async fn settings_set(
    state: State<'_, AppState>,
    preferences: Preferences,
) -> ApiResult<Preferences> {
    Ok(state.core.set_preferences(preferences).await?)
}
