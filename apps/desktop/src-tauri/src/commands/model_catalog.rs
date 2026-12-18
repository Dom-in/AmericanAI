//! The model catalogue (aai-models). Reading is open to the webview; every
//! change is made as the signed-in session and recorded in the audit trail.
//!
//! `catalog_refresh` is not connected yet: it needs the gateway listing hook
//! (INTEGRATION_PLAN.md §1.2) and the catalogue sync in aai-app (Batch B).

use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use aai_app::change_audit::ChangeRecord;
use aai_core::{Event, EventKind};
use aai_models::{
    Capability, CatalogEntry, ManualModel, ManualPatch, ModelKey, ModelPage, ModelQuery,
    PriceInput, Scope, ScopeListingStatus, SettingsPatch, TierInput,
};
use serde_json::json;
use tauri::State;

#[tauri::command]
pub async fn catalog_search(state: State<'_, AppState>, query: ModelQuery) -> ApiResult<ModelPage> {
    Ok(state.core.catalog.search(&query).await?)
}

#[tauri::command]
pub async fn catalog_get(state: State<'_, AppState>, key: ModelKey) -> ApiResult<CatalogEntry> {
    Ok(state.core.catalog.require(&key).await?)
}

#[tauri::command]
pub async fn catalog_listing_status(
    state: State<'_, AppState>,
) -> ApiResult<Vec<ScopeListingStatus>> {
    Ok(state.core.catalog.listing_statuses().await?)
}

#[tauri::command]
pub async fn catalog_refresh(_state: State<'_, AppState>) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected("Refreshing the model catalogue"))
}

async fn record(
    state: &AppState,
    action: &str,
    key: &ModelKey,
    details: serde_json::Value,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    state
        .core
        .record_change(
            &actor,
            ChangeRecord::new(action, "catalog_model")
                .id(model_id)
                .details(details),
        )
        .await;
    Ok(())
}

/// Add a model by hand. Only the catalogue is changed: an account-scoped
/// model is not added to the gateway registry here (Batch B, §3.1).
#[tauri::command]
pub async fn catalog_add_manual(
    state: State<'_, AppState>,
    scope: Scope,
    model: ManualModel,
) -> ApiResult<CatalogEntry> {
    state.owner.current().await?;
    let scope_json = json!(scope);
    let entry = state.core.catalog.add_manual(scope, &model).await?;
    record(
        &state,
        "catalog.model.add",
        &entry.model_id,
        json!({ "scope": scope_json, "model": model }),
    )
    .await?;
    state.core.bus.publish(Event::new(
        EventKind::CatalogModelsAdded,
        format!(
            "Model {} was added to the catalogue by hand",
            entry.model_id
        ),
        json!({ "models": [entry.model_id.clone()], "source": "manual" }),
    ));
    Ok(entry)
}

#[tauri::command]
pub async fn catalog_edit(
    state: State<'_, AppState>,
    key: ModelKey,
    patch: ManualPatch,
) -> ApiResult<CatalogEntry> {
    state.owner.current().await?;
    let entry = state.core.catalog.edit_model(&key, &patch).await?;
    record(
        &state,
        "catalog.model.edit",
        &key.model_id,
        json!({ "key": key, "change": json!(patch) }),
    )
    .await?;
    Ok(entry)
}

#[tauri::command]
pub async fn catalog_reset_capability(
    state: State<'_, AppState>,
    key: ModelKey,
    capability: Capability,
) -> ApiResult<CatalogEntry> {
    state.owner.current().await?;
    state
        .core
        .catalog
        .reset_capability(&key, capability)
        .await?;
    record(
        &state,
        "catalog.model.reset_capability",
        &key.model_id,
        json!({ "key": key, "change": capability }),
    )
    .await?;
    Ok(state.core.catalog.require(&key).await?)
}

#[tauri::command]
pub async fn catalog_remove_manual(state: State<'_, AppState>, key: ModelKey) -> ApiResult<()> {
    state.owner.current().await?;
    state.core.catalog.remove_manual(&key).await?;
    record(
        &state,
        "catalog.model.remove",
        &key.model_id,
        json!({ "key": key }),
    )
    .await
}

#[tauri::command]
pub async fn catalog_set_settings(
    state: State<'_, AppState>,
    key: ModelKey,
    patch: SettingsPatch,
) -> ApiResult<CatalogEntry> {
    state.owner.current().await?;
    let entry = state.core.catalog.update_settings(&key, &patch).await?;
    record(
        &state,
        "catalog.model.settings",
        &key.model_id,
        json!({ "key": key, "change": json!(patch) }),
    )
    .await?;
    Ok(entry)
}

#[tauri::command]
pub async fn catalog_set_price(
    state: State<'_, AppState>,
    key: ModelKey,
    price: Option<PriceInput>,
) -> ApiResult<CatalogEntry> {
    state.owner.current().await?;
    let entry = state.core.catalog.set_price(&key, price.as_ref()).await?;
    record(
        &state,
        "catalog.model.price",
        &key.model_id,
        json!({ "key": key, "change": json!(price) }),
    )
    .await?;
    Ok(entry)
}

#[tauri::command]
pub async fn catalog_set_tier(
    state: State<'_, AppState>,
    key: ModelKey,
    tier: TierInput,
) -> ApiResult<CatalogEntry> {
    state.owner.current().await?;
    let entry = state.core.catalog.set_access_tier(&key, &tier).await?;
    record(
        &state,
        "catalog.model.access_tier",
        &key.model_id,
        json!({ "key": key, "change": json!(tier) }),
    )
    .await?;
    Ok(entry)
}
