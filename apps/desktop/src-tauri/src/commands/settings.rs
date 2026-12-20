use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::Preferences;
use aai_app::Readable;
use aai_app::company_settings::CompanySafetySettings;
use aai_core::id::CompanyId;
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

/// A company's stored safety switches: whether unpriced usage may continue
/// under a money cap, and whether standing grants are forbidden. They are
/// changed with `budget_set_allow_unpriced` and `grant_set_forbid_standing`.
#[tauri::command]
pub async fn company_safety_settings_get(
    state: State<'_, AppState>,
    company_id: CompanyId,
) -> ApiResult<CompanySafetySettings> {
    Ok(state
        .reading(Readable::Company(company_id))
        .await?
        .company_safety_settings(company_id)
        .await?)
}
