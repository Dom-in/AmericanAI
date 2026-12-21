//! Automations. Reading is open to the webview; every change and every
//! decision is made as the signed-in session and authorised and audited by
//! `AppCore` (see `aai_app::automations`).

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::Readable;
use aai_app::automations::calendar::ScheduleCalendar;
use aai_app::automations::github::{GitHubWatchSpec, GitHubWatchView};
use aai_app::automations::plain::{PhraseReading, ScheduledTaskDraft, ScheduledTaskPreview};
use aai_app::automations::{
    AskStep, AutomationApproval, AutomationRunDetail, AutomationRunView, AutomationTemplateView,
    AutomationView, CheckChoices, CheckSource, HookSpec, ModelPick, RunNowOutcome, RunOptions,
    Workflow, WorkflowId, WorkflowRun, WorkflowRunId,
};
use aai_core::id::CompanyId;
use chrono::{DateTime, Utc};
use tauri::State;

#[tauri::command]
pub async fn automation_templates(
    state: State<'_, AppState>,
) -> ApiResult<Vec<AutomationTemplateView>> {
    Ok(state.signed_in().await?.automation_templates())
}

#[tauri::command]
pub async fn automations_list(
    state: State<'_, AppState>,
    company_id: Option<CompanyId>,
) -> ApiResult<Vec<AutomationView>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.automations_list_for(&actor, company_id).await?)
}

/// Create from a starter; it starts switched off. `timezone` is the owner's IANA zone.
#[tauri::command]
pub async fn automation_create(
    state: State<'_, AppState>,
    template: String,
    company_id: Option<CompanyId>,
    timezone: Option<String>,
) -> ApiResult<Workflow> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .automation_create(&actor, &template, company_id, timezone.as_deref())
        .await?)
}

/// Create an owner event hook ("On event": one event, one action). It starts
/// switched off; authorised and audited like any new automation.
#[tauri::command]
pub async fn automation_create_hook(
    state: State<'_, AppState>,
    hook: HookSpec,
) -> ApiResult<Workflow> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.automation_create_hook(&actor, &hook).await?)
}

/// Read "Every Monday at 9, summarise open PRs" in code, without a model.
/// Changes nothing.
#[tauri::command]
pub async fn schedule_phrase_read(
    state: State<'_, AppState>,
    text: String,
) -> ApiResult<PhraseReading> {
    Ok(state.signed_in().await?.schedule_phrase_read(&text))
}

/// The next runs, the estimated cost and what the employee may use, for a
/// schedule the owner has not confirmed yet. Changes nothing.
#[tauri::command]
pub async fn scheduled_task_preview(
    state: State<'_, AppState>,
    draft: ScheduledTaskDraft,
) -> ApiResult<ScheduledTaskPreview> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.scheduled_task_preview(&actor, &draft).await?)
}

/// Save the schedule the owner confirmed; `enable` switches it on at once.
#[tauri::command]
pub async fn automation_create_scheduled_task(
    state: State<'_, AppState>,
    draft: ScheduledTaskDraft,
    enable: bool,
) -> ApiResult<Workflow> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .automation_create_scheduled_task(&actor, &draft, enable)
        .await?)
}

#[tauri::command]
pub async fn automation_set_enabled(
    state: State<'_, AppState>,
    id: WorkflowId,
    enabled: bool,
) -> ApiResult<Workflow> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .automation_set_enabled(&actor, id, enabled)
        .await?)
}

#[tauri::command]
pub async fn automation_delete(state: State<'_, AppState>, id: WorkflowId) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.automation_delete(&actor, id).await?)
}

#[tauri::command]
pub async fn automation_run_now(
    state: State<'_, AppState>,
    id: WorkflowId,
) -> ApiResult<RunNowOutcome> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.automation_run_now(&actor, id).await?)
}

#[tauri::command]
pub async fn automation_runs(
    state: State<'_, AppState>,
    workflow_id: Option<WorkflowId>,
    limit: u32,
) -> ApiResult<Vec<AutomationRunView>> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .automation_runs_for(&actor, workflow_id, limit)
        .await?)
}

#[tauri::command]
pub async fn automation_run_get(
    state: State<'_, AppState>,
    id: WorkflowRunId,
) -> ApiResult<AutomationRunDetail> {
    Ok(state
        .reading(Readable::AutomationRun(id))
        .await?
        .automation_run(id)
        .await?)
}

#[tauri::command]
pub async fn automation_approvals(
    state: State<'_, AppState>,
) -> ApiResult<Vec<AutomationApproval>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.automation_approvals_for(&actor).await?)
}

/// Ask the owner before `step` runs, or (`null`) stop asking. Applies to runs
/// that start from now on.
#[tauri::command]
pub async fn automation_ask_set(
    state: State<'_, AppState>,
    id: WorkflowId,
    step: String,
    ask: Option<AskStep>,
) -> ApiResult<Workflow> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .automation_ask_set(&actor, id, &step, ask.as_ref())
        .await?)
}

/// Approve or reject the step a run is held at.
#[tauri::command]
pub async fn automation_decide(
    state: State<'_, AppState>,
    id: WorkflowRunId,
    approve: bool,
    note: Option<String>,
) -> ApiResult<WorkflowRun> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .automation_decide(&actor, id, approve, note)
        .await?)
}

#[tauri::command]
pub async fn automation_cancel_run(
    state: State<'_, AppState>,
    id: WorkflowRunId,
) -> ApiResult<WorkflowRun> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.automation_cancel_run(&actor, id).await?)
}

/// Settle a run interrupted mid-action: run the step again, or fail the run.
#[tauri::command]
pub async fn automation_resolve(
    state: State<'_, AppState>,
    id: WorkflowRunId,
    retry: bool,
) -> ApiResult<WorkflowRun> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.automation_resolve(&actor, id, retry).await?)
}

// ---- automation health (INTEGRATION_PLAN.md §2.7, §3.7) ---------------------

#[tauri::command]
pub async fn automation_health_summary(
    state: State<'_, AppState>,
    company_id: Option<CompanyId>,
) -> ApiResult<aai_automation::HealthSummary> {
    Ok(state
        .reading(Readable::work_of(company_id))
        .await?
        .automation
        .health_summary(company_id)
        .await?)
}

#[tauri::command]
pub async fn automation_health(
    state: State<'_, AppState>,
    id: WorkflowId,
) -> ApiResult<aai_automation::AutomationHealth> {
    Ok(state
        .reading(Readable::Automation(id))
        .await?
        .automation
        .health(id)
        .await?)
}

#[tauri::command]
pub async fn automation_incidents(
    state: State<'_, AppState>,
    id: Option<WorkflowId>,
    open_only: bool,
    limit: u32,
) -> ApiResult<Vec<aai_automation::Incident>> {
    let limit = limit.clamp(1, 500);
    match id {
        Some(id) => Ok(state
            .reading(Readable::Automation(id))
            .await?
            .automation
            .incidents(Some(id), open_only, limit)
            .await?),
        None => {
            let actor = state.owner.current().await?.actor();
            Ok(state
                .core
                .automation_incidents_for(&actor, open_only, limit)
                .await?)
        }
    }
}

/// Acknowledge an automation incident as the signed-in person; audited.
#[tauri::command]
pub async fn automation_acknowledge_incident(
    state: State<'_, AppState>,
    incident_id: aai_automation::IncidentId,
) -> ApiResult<aai_automation::Incident> {
    let session = state.owner.current().await?;
    let actor = session.actor();
    let by = aai_automation::HumanActor::new(format!("user:{}", session.user_id()))
        .map_err(aai_core::CoreError::Invalid)?;
    let incident = state
        .core
        .automation
        .acknowledge_incident(incident_id, &by)
        .await?;
    state
        .core
        .record_change(
            &actor,
            aai_app::change_audit::ChangeRecord::new(
                "automation.incident.acknowledge",
                "automation_incident",
            )
            .id(incident_id),
        )
        .await;
    Ok(incident)
}

#[tauri::command]
pub async fn automation_company_model_cap(
    state: State<'_, AppState>,
    company_id: CompanyId,
) -> ApiResult<aai_automation::ModelRunUsage> {
    Ok(state
        .reading(Readable::Company(company_id))
        .await?
        .automation
        .company_model_runs(company_id)
        .await?)
}

/// Set (or clear, with `null`) how many model-using automation runs a
/// company may start per day; audited.
#[tauri::command]
pub async fn automation_company_model_cap_set(
    state: State<'_, AppState>,
    company_id: CompanyId,
    cap: Option<u32>,
) -> ApiResult<aai_automation::ModelRunUsage> {
    let actor = state.owner.current().await?.actor();
    state
        .core
        .security
        .require(
            &actor,
            aai_security::Action::CompanyUpdate,
            &aai_security::Resource::Company(company_id),
        )
        .await?;
    let usage = state
        .core
        .automation
        .set_company_model_cap(company_id, Some(cap))
        .await?;
    state
        .core
        .record_change(
            &actor,
            aai_app::change_audit::ChangeRecord::new("automation.model_cap.set", "company")
                .id(company_id)
                .company(company_id)
                .details(serde_json::json!({ "cap": cap })),
        )
        .await;
    Ok(usage)
}

/// Fire times of every scheduled automation and wake timer in `(from, to]`
/// (from now on, at most 62 days), with each schedule's monthly cost range.
#[tauri::command]
pub async fn schedule_calendar(
    state: State<'_, AppState>,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> ApiResult<ScheduleCalendar> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.schedule_calendar_for(&actor, from, to).await?)
}

/// Set or remove (`null`) "ask me when one run would exceed $X". A run
/// above it waits for the owner's approval.
#[tauri::command]
pub async fn automation_cost_limit_set(
    state: State<'_, AppState>,
    id: WorkflowId,
    limit_usd: Option<f64>,
) -> ApiResult<Option<f64>> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .automation_cost_limit_set(&actor, id, limit_usd)
        .await?)
}

// ---- automations started by GitHub --------------------------------------------

/// Every automation GitHub starts, with its last check and newest events.
#[tauri::command]
pub async fn github_watches_list(state: State<'_, AppState>) -> ApiResult<Vec<GitHubWatchView>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.github_watches_for(&actor).await?)
}

/// Create an automation that a new issue, a label or a review comment by a
/// listed person starts. Owner only, audited; it starts switched off.
#[tauri::command]
pub async fn github_watch_create(
    state: State<'_, AppState>,
    spec: GitHubWatchSpec,
) -> ApiResult<Workflow> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.github_watch_create(&actor, &spec).await?)
}

/// Save when an automation runs (its own trigger or after another one), what
/// happens to missed times, and how often a failed step is tried again.
#[tauri::command]
pub async fn automation_run_options_set(
    state: State<'_, AppState>,
    id: WorkflowId,
    options: RunOptions,
) -> ApiResult<RunOptions> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .automation_run_options_set(&actor, id, &options)
        .await?)
}

/// What a company's automations can watch for changes.
#[tauri::command]
pub async fn automation_check_choices(
    state: State<'_, AppState>,
    company_id: CompanyId,
) -> ApiResult<CheckChoices> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .automation_check_choices(&actor, company_id)
        .await?)
}

/// Look for changes before the work starts, or (`null`) do it every time.
#[tauri::command]
pub async fn automation_check_set(
    state: State<'_, AppState>,
    id: WorkflowId,
    source: Option<CheckSource>,
) -> ApiResult<Workflow> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .automation_check_set(&actor, id, source.as_ref())
        .await?)
}

/// The model for one automation's work; `null`: the employee's usual one.
#[tauri::command]
pub async fn automation_model_set(
    state: State<'_, AppState>,
    id: WorkflowId,
    model: Option<ModelPick>,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .automation_model_set(&actor, id, model.as_ref())
        .await?)
}
