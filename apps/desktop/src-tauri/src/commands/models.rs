use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::local_detect::LocalFinding;
use aai_app::{LocalProbe, ModelEntry};
use aai_core::id::AccountId;
use aai_gateway::{DiscoveryReport, ModelOverrides, ProviderKind};
use tauri::State;

/// Ask the account which models it offers and sync the registry and the
/// model catalogue from that listing. A failed listing is recorded in the
/// catalogue (nothing is removed) and returned as the error. The connection
/// test is `test_connection`.
#[tauri::command]
pub async fn models_discover(
    state: State<'_, AppState>,
    account_id: AccountId,
) -> ApiResult<DiscoveryReport> {
    Ok(state.core.discover_and_catalog(account_id).await?.0)
}

#[tauri::command]
pub async fn models_list(
    state: State<'_, AppState>,
    account_id: Option<AccountId>,
) -> ApiResult<Vec<ModelEntry>> {
    Ok(state.core.model_catalog(account_id).await?)
}

/// Register a model id the provider does not list.
#[tauri::command]
pub async fn model_add_manual(
    state: State<'_, AppState>,
    account_id: AccountId,
    model_id: String,
) -> ApiResult<()> {
    Ok(state.core.add_manual_model(account_id, &model_id).await?)
}

#[tauri::command]
pub async fn model_set_overrides(
    state: State<'_, AppState>,
    account_id: AccountId,
    model_id: String,
    overrides: ModelOverrides,
) -> ApiResult<()> {
    Ok(state
        .core
        .gateway
        .set_model_overrides(account_id, &model_id, &overrides)
        .await?)
}

/// Probe one local model server (at `base_url`, or its default address). Creates nothing.
#[tauri::command]
pub async fn local_probe(
    state: State<'_, AppState>,
    provider: ProviderKind,
    base_url: Option<String>,
) -> ApiResult<LocalProbe> {
    Ok(state.core.probe_local(provider, base_url).await?)
}

/// Probe every local provider at its default address.
#[tauri::command]
pub async fn local_probe_all(state: State<'_, AppState>) -> ApiResult<Vec<LocalProbe>> {
    Ok(state.core.probe_all_local().await?)
}

/// Detect local model servers on this computer's fixed port list. Only on
/// the owner's request; creates nothing.
#[tauri::command]
pub async fn local_detect(state: State<'_, AppState>) -> ApiResult<Vec<LocalFinding>> {
    Ok(state.core.detect_local().await?)
}
