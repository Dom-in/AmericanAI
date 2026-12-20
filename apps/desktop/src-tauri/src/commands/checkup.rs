//! "Check my setup" (aai-checkup): read-only checks with findings, and
//! applying one offered fix after the owner's click. Each fix runs through
//! the existing authorised call it names (`AppCore::checkup_apply_fix`), so
//! the permission check and the audit entry happen there.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::change_audit::ChangeRecord;
use aai_app::checkup::FixOutcome;
use aai_app::storage_health::{CompactOutcome, RetentionSettings, StorageReport};
use aai_checkup::{CheckupConfig, FixAction, Report};
use aai_core::{Event, EventKind};
use aai_storage::maintenance::{RetentionCount, RetentionKind};
use tauri::State;

#[tauri::command]
pub async fn checkup_run(
    state: State<'_, AppState>,
    config: Option<CheckupConfig>,
) -> ApiResult<Report> {
    let actor = state.owner.current().await?.actor();
    let config = config.unwrap_or_default();
    let report = state.core.checkup(&config).await;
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

/// Apply one fix. Only from a click of the signed-in person; one fix per
/// call. The front end re-runs the checkup afterwards.
#[tauri::command]
pub async fn checkup_apply_fix(
    state: State<'_, AppState>,
    fix: FixAction,
) -> ApiResult<FixOutcome> {
    let actor = state.owner.current().await?.actor();
    let outcome = state.core.checkup_apply_fix(&actor, &fix).await?;
    if matches!(outcome, FixOutcome::Applied { .. }) {
        state
            .core
            .record_change(
                &actor,
                ChangeRecord::new("checkup.fix", "app").details(serde_json::json!({ "fix": fix })),
            )
            .await;
    }
    Ok(outcome)
}

/// Storage health: sizes, growth from saved measurements, largest tables and
/// retention previews. Reading it saves a measurement; nothing else changes.
#[tauri::command]
pub async fn storage_report(state: State<'_, AppState>) -> ApiResult<StorageReport> {
    state.owner.current().await?;
    Ok(state.core.storage_report().await?)
}

/// Save the retention choices. Deletes nothing (authorised and audited).
#[tauri::command]
pub async fn storage_set_retention(
    state: State<'_, AppState>,
    settings: RetentionSettings,
) -> ApiResult<RetentionSettings> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.storage_set_retention(&actor, settings).await?)
}

/// Delete now what one saved retention rule removes, after the owner
/// confirmed it. Authorised and audited before any row goes.
#[tauri::command]
pub async fn storage_apply_retention(
    state: State<'_, AppState>,
    kind: RetentionKind,
) -> ApiResult<RetentionCount> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.storage_apply_retention(&actor, kind).await?)
}

/// Compact the database after the owner approved it; refused with the
/// reason while work is running.
#[tauri::command]
pub async fn storage_compact(state: State<'_, AppState>) -> ApiResult<CompactOutcome> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.storage_compact(&actor).await?)
}
