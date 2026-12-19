//! "Check my setup" (aai-checkup): read-only checks with findings. Applying
//! a fix is not connected yet: each fix must be dispatched to the existing
//! authorised admin command it names (Batch D, §2.10).

use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use aai_app::change_audit::ChangeRecord;
use aai_checkup::{CheckContext, CheckupConfig, Report};
use aai_core::{Event, EventKind};
use tauri::State;

#[tauri::command]
pub async fn checkup_run(
    state: State<'_, AppState>,
    config: Option<CheckupConfig>,
) -> ApiResult<Report> {
    let actor = state.owner.current().await?.actor();
    let config = config.unwrap_or_default();
    let report =
        aai_checkup::run_checkup(&state.core.db, &config, &CheckContext::from_environment()).await;
    state
        .core
        .record_change(
            &actor,
            ChangeRecord::new("checkup.run", "app")
                .details(serde_json::json!({ "config": config })),
        )
        .await;
    state.core.bus.publish(Event::new(
        EventKind::CheckupCompleted,
        "A setup check was run",
        serde_json::Value::Null,
    ));
    Ok(report)
}

#[tauri::command]
pub async fn checkup_apply_fix(
    _state: State<'_, AppState>,
    _fix: serde_json::Value,
) -> ApiResult<serde_json::Value> {
    Err(ApiError::not_connected("Applying a setup fix"))
}
