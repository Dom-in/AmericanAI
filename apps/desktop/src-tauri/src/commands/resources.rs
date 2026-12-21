//! AI Resources: accounts and local servers with health, cooldowns, failures,
//! recorded usage and known limits; the default fallback order and its preview.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::Readable;
use aai_app::resources::FallbackEntry;
use aai_app::resources::{ResourcesOverview, RoutingPreview, SampleTask};
use tauri::State;

/// `utc_offset_minutes` is the caller's offset east of UTC, so "today" is the user's today.
#[tauri::command]
pub async fn resources_overview(
    state: State<'_, AppState>,
    utc_offset_minutes: i32,
) -> ApiResult<ResourcesOverview> {
    Ok(state
        .reading(Readable::EveryCompany)
        .await?
        .resources_overview(utc_offset_minutes)
        .await?)
}

/// Save the default fallback order (most preferred first; empty clears it).
#[tauri::command]
pub async fn fallback_order_set(
    state: State<'_, AppState>,
    order: Vec<FallbackEntry>,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.set_fallback_order(&actor, order).await?)
}

/// What the router would pick for a sample task under `order`, without sending anything.
#[tauri::command]
pub async fn routing_preview(
    state: State<'_, AppState>,
    order: Vec<FallbackEntry>,
    sample: SampleTask,
) -> ApiResult<RoutingPreview> {
    Ok(state
        .signed_in()
        .await?
        .routing_preview(order, sample)
        .await?)
}
