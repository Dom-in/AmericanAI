//! Pausing employees, departments and companies; wake rules; quiet-run
//! thresholds (aai-org). The organisation service authorises each change from
//! the signed-in session's actor; this layer records it in the audit trail and
//! announces pauses as `WorkPaused` / `WorkResumed`.
//!
//! At run time a pause holds work at pick-up and parks running work after its
//! current step; resuming starts the held work again (aai-app `safety::pauses`).
//! Wake rules apply in `safety::wakes`; the quiet-run levels of running work
//! (`company_quiet_runs`, display only) come from `safety::quiet`.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::Readable;
use aai_app::change_audit::ChangeRecord;
use aai_app::safety::{HeldWork, QuietRuns};
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{Event, EventKind};
use aai_org::{PauseReason, PauseRecord, PauseScope, QuietThresholds, SettingsChange, WakeRules};
use serde_json::json;
use std::collections::HashMap;
use tauri::State;

fn announce(state: &AppState, kind: EventKind, summary: &str, record: &PauseRecord) {
    state.core.bus.publish(Event::new(
        kind,
        summary,
        json!({
            "company_id": record.company_id,
            "employee_id": match record.scope { PauseScope::Employee(e) => Some(e), _ => None },
            "scope": record.scope,
            "pause": record.id,
        }),
    ));
}

#[tauri::command]
pub async fn org_pause(
    state: State<'_, AppState>,
    scope: PauseScope,
    reason: String,
) -> ApiResult<PauseRecord> {
    pause_scope(&state, scope, &reason).await
}

/// Pause as the signed-in owner, on record and announced (the window and the
/// tray menu).
pub(crate) async fn pause_scope(
    state: &AppState,
    scope: PauseScope,
    reason: &str,
) -> ApiResult<PauseRecord> {
    let actor = state.owner.current().await?.actor();
    let record = state.core.pause_work(scope, reason, &actor).await?;
    state
        .core
        .record_change(
            &actor,
            ChangeRecord::new("org.pause", "pause")
                .id(&record.id)
                .company(record.company_id)
                .details(json!({ "scope": scope, "reason": reason })),
        )
        .await;
    announce(state, EventKind::WorkPaused, "Work was paused", &record);
    Ok(record)
}

#[tauri::command]
pub async fn org_resume(
    state: State<'_, AppState>,
    scope: PauseScope,
    note: Option<String>,
) -> ApiResult<PauseRecord> {
    resume_scope(&state, scope, &note.unwrap_or_default()).await
}

/// Resume as the signed-in owner, on record and announced.
pub(crate) async fn resume_scope(
    state: &AppState,
    scope: PauseScope,
    note: &str,
) -> ApiResult<PauseRecord> {
    let actor = state.owner.current().await?.actor();
    let (record, restarted) = state.core.resume_work(scope, note, &actor).await?;
    for r in restarted.iter().filter(|r| !r.started) {
        tracing::info!(task = %r.task_id, reason = ?r.error, "held work was not started again after a resume");
    }
    state
        .core
        .record_change(
            &actor,
            ChangeRecord::new("org.resume", "pause")
                .id(&record.id)
                .company(record.company_id)
                .details(json!({ "scope": scope, "note": note })),
        )
        .await;
    announce(state, EventKind::WorkResumed, "Work was resumed", &record);
    Ok(record)
}

/// Work the pauses are holding right now (not started, left as it was).
#[tauri::command]
pub async fn work_held(
    state: State<'_, AppState>,
    company_id: Option<CompanyId>,
) -> ApiResult<Vec<HeldWork>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.work_held_for(&actor, company_id).await?)
}

#[tauri::command]
pub async fn org_active_pauses(
    state: State<'_, AppState>,
    company_id: CompanyId,
) -> ApiResult<Vec<PauseRecord>> {
    Ok(state
        .reading(Readable::Company(company_id))
        .await?
        .org
        .active_pauses(company_id)
        .await?)
}

#[tauri::command]
pub async fn org_paused_employees(
    state: State<'_, AppState>,
    company_id: CompanyId,
) -> ApiResult<HashMap<EmployeeId, PauseReason>> {
    Ok(state
        .reading(Readable::Company(company_id))
        .await?
        .org
        .paused_employees(company_id)
        .await?)
}

#[tauri::command]
pub async fn org_pause_history(
    state: State<'_, AppState>,
    company_id: CompanyId,
    limit: u32,
) -> ApiResult<Vec<PauseRecord>> {
    Ok(state
        .reading(Readable::Company(company_id))
        .await?
        .org
        .pause_history(company_id, limit)
        .await?)
}

#[tauri::command]
pub async fn employee_wake_rules(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
) -> ApiResult<WakeRules> {
    Ok(state
        .reading(Readable::Employee(employee_id))
        .await?
        .org
        .wake_rules(employee_id)
        .await?)
}

#[tauri::command]
pub async fn employee_wake_rules_set(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
    rules: WakeRules,
) -> ApiResult<SettingsChange<WakeRules>> {
    let actor = state.owner.current().await?.actor();
    let change = state
        .core
        .org
        .set_wake_rules(employee_id, rules, &actor)
        .await?;
    state
        .core
        .record_change(
            &actor,
            ChangeRecord::new("org.wake_rules.set", "employee")
                .id(employee_id)
                .details(json!({ "before": change.before, "after": change.after })),
        )
        .await;
    Ok(change)
}

#[tauri::command]
pub async fn company_quiet_thresholds(
    state: State<'_, AppState>,
    company_id: CompanyId,
) -> ApiResult<QuietThresholds> {
    Ok(state
        .reading(Readable::Company(company_id))
        .await?
        .org
        .quiet_thresholds(company_id)
        .await?)
}

#[tauri::command]
pub async fn company_quiet_thresholds_set(
    state: State<'_, AppState>,
    company_id: CompanyId,
    thresholds: QuietThresholds,
) -> ApiResult<SettingsChange<QuietThresholds>> {
    let actor = state.owner.current().await?.actor();
    let change = state
        .core
        .org
        .set_quiet_thresholds(company_id, thresholds, &actor)
        .await?;
    state
        .core
        .record_change(
            &actor,
            ChangeRecord::new("org.quiet_thresholds.set", "company")
                .id(company_id)
                .company(company_id)
                .details(json!({ "before": change.before, "after": change.after })),
        )
        .await;
    Ok(change)
}

/// Running work of the company with how long each has gone without progress.
/// Display only: nothing acts on the level.
#[tauri::command]
pub async fn company_quiet_runs(
    state: State<'_, AppState>,
    company_id: CompanyId,
) -> ApiResult<QuietRuns> {
    Ok(state
        .reading(Readable::Company(company_id))
        .await?
        .quiet_runs(company_id, aai_core::now())
        .await?)
}
