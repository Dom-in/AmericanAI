//! Router fallback (aai-router): which employees are on a fallback, open
//! circuit breakers, and the default fallback chain.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::Readable;
use aai_app::change_audit::ChangeRecord;
use aai_core::id::EmployeeId;
use aai_router::fallback::{Breaker, FallbackChain, FallbackState};
use tauri::State;

#[tauri::command]
pub async fn router_fallback_status(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
) -> ApiResult<Option<FallbackState>> {
    Ok(state
        .reading(Readable::Employee(employee_id))
        .await?
        .router
        .fallback_status(employee_id)
        .await?)
}

#[tauri::command]
pub async fn router_breakers(state: State<'_, AppState>) -> ApiResult<Vec<Breaker>> {
    Ok(state.signed_in().await?.router.breakers().await?)
}

#[tauri::command]
pub async fn router_default_chain_get(state: State<'_, AppState>) -> ApiResult<FallbackChain> {
    Ok(state
        .signed_in()
        .await?
        .router
        .default_fallback_chain()
        .await?)
}

/// Replace the default fallback chain, as the signed-in session; audited.
#[tauri::command]
pub async fn router_default_chain_set(
    state: State<'_, AppState>,
    chain: FallbackChain,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    state.core.router.set_default_fallback_chain(&chain).await?;
    state
        .core
        .record_change(
            &actor,
            ChangeRecord::new("router.default_chain.set", "router_default_chain")
                .details(serde_json::json!({ "chain": chain })),
        )
        .await;
    Ok(())
}
