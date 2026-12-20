//! "Done" waits for the merge: where a task stands with its pull requests,
//! accepted work that waits, and the owner's switch per project. Nothing
//! here merges anything.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::Readable;
use aai_app::merged_done::{MergeWaitView, ProjectMergeRule, TaskMergeStatus};
use aai_core::id::{CompanyId, ProjectId, TaskId};
use tauri::State;

#[tauri::command]
pub async fn task_merge_status(
    state: State<'_, AppState>,
    task_id: TaskId,
) -> ApiResult<TaskMergeStatus> {
    Ok(state
        .reading(Readable::Task(task_id))
        .await?
        .task_merge_status(task_id)
        .await?)
}

/// Ask the hosting service now; finishes the task if it was accepted and is merged.
#[tauri::command]
pub async fn task_merge_check(
    state: State<'_, AppState>,
    task_id: TaskId,
) -> ApiResult<TaskMergeStatus> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.task_merge_check(&actor, task_id).await?)
}

/// Accepted work that only waits for a merge.
#[tauri::command]
pub async fn merge_waits(
    state: State<'_, AppState>,
    company_id: Option<CompanyId>,
) -> ApiResult<Vec<MergeWaitView>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.merge_waits_for(&actor, company_id).await?)
}

#[tauri::command]
pub async fn project_merge_rule(
    state: State<'_, AppState>,
    project_id: ProjectId,
) -> ApiResult<ProjectMergeRule> {
    Ok(state
        .reading(Readable::Project(project_id))
        .await?
        .project_merge_rule(project_id)
        .await?)
}

/// Owner only; audited.
#[tauri::command]
pub async fn project_merge_rule_set(
    state: State<'_, AppState>,
    project_id: ProjectId,
    required: bool,
) -> ApiResult<ProjectMergeRule> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .project_merge_rule_set(&actor, project_id, required)
        .await?)
}
