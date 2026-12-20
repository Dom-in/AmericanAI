//! Work in progress: starting and stopping employee runs, and what is running now.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::overlap::OverlapNotice;
use aai_app::review_throttle::{HeldStart, ReviewWait};
use aai_app::{ActiveWork, Briefing, Change, ResumeAttempt, RunDetail, RunSummary, WorkCounts};
use aai_core::id::{CompanyId, EmployeeId, RunId, TaskId};
use tauri::State;

/// Start (or continue) work on an assigned task. Returns at once; progress arrives as events.
#[tauri::command]
pub async fn work_start(state: State<'_, AppState>, task_id: TaskId) -> ApiResult<ActiveWork> {
    Ok(state
        .changing(Change::Task(task_id))
        .await?
        .start_task_work(task_id)
        .await?)
}

#[tauri::command]
pub async fn work_assign_and_start(
    state: State<'_, AppState>,
    task_id: TaskId,
    employee_id: EmployeeId,
) -> ApiResult<ActiveWork> {
    Ok(state
        .changing(Change::Task(task_id))
        .await?
        .assign_and_start(task_id, employee_id)
        .await?)
}

/// Ask an executing run to stop. It pauses after the step in flight.
#[tauri::command]
pub async fn work_stop(state: State<'_, AppState>, run_id: RunId) -> ApiResult<()> {
    Ok(state
        .changing(Change::Run(run_id))
        .await?
        .stop_run(run_id)
        .await?)
}

#[tauri::command]
pub async fn work_running(state: State<'_, AppState>) -> ApiResult<Vec<ActiveWork>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.work_running_for(&actor).await?)
}

/// Tasks of the company that overlap (or would) with other work on the same
/// files, with the reason and what was done about it. For the task board.
#[tauri::command]
pub async fn work_overlaps(
    state: State<'_, AppState>,
    company_id: CompanyId,
) -> ApiResult<Vec<OverlapNotice>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.work_overlaps_for(&actor, company_id).await?)
}

/// Tasks of the company whose start waits because the owner's review queue
/// is at the company's limit. For the task board.
#[tauri::command]
pub async fn work_review_waits(
    state: State<'_, AppState>,
    company_id: CompanyId,
) -> ApiResult<Vec<ReviewWait>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.work_review_waits(&actor, company_id).await?)
}

/// Start the company's held tasks, also those the emergency stop left
/// waiting for a person. What cannot start yet stays held with the reason.
#[tauri::command]
pub async fn work_start_held(
    state: State<'_, AppState>,
    company_id: CompanyId,
) -> ApiResult<HeldStart> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.start_held_tasks(&actor, company_id).await?)
}

/// Counts for the status bar.
#[tauri::command]
pub async fn work_counts(state: State<'_, AppState>) -> ApiResult<WorkCounts> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.work_counts_for(&actor).await?)
}

/// Retry every run that is waiting for a model.
#[tauri::command]
pub async fn work_resume_waiting(state: State<'_, AppState>) -> ApiResult<Vec<ResumeAttempt>> {
    Ok(state
        .changing(Change::EveryCompany)
        .await?
        .resume_waiting()
        .await?)
}

#[tauri::command]
pub async fn work_dismiss_error(state: State<'_, AppState>, task_id: TaskId) -> ApiResult<()> {
    state
        .changing(Change::Task(task_id))
        .await?
        .clear_work_error(task_id);
    Ok(())
}

/// Unfinished runs first, then the most recently finished ones.
#[tauri::command]
pub async fn agent_runs(
    state: State<'_, AppState>,
    company_id: Option<CompanyId>,
    recent_finished: usize,
) -> ApiResult<Vec<RunSummary>> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .agent_runs_for(&actor, company_id, recent_finished)
        .await?)
}

/// One run with its transcript, tool executions and handovers.
#[tauri::command]
pub async fn run_get(state: State<'_, AppState>, id: RunId) -> ApiResult<RunDetail> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.run_detail(&actor, id).await?)
}

/// The live run wall: a tile per unfinished run, from recorded rows only.
#[tauri::command]
pub async fn run_wall(state: State<'_, AppState>) -> ApiResult<Vec<aai_app::run_wall::WallTile>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.run_wall(&actor).await?)
}

/// Home: what needs the owner, then what is in progress.
#[tauri::command]
pub async fn briefing(state: State<'_, AppState>) -> ApiResult<Briefing> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.briefing_for(&actor).await?)
}
