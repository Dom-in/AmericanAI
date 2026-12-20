//! Plan, then approve, then execute (aai-app `plan_first`). Setting the
//! option and editing a held plan are done as the signed-in person; the core
//! authorises and audits both. Approving a plan or requesting changes uses
//! `approval_approve` / `approval_reject`, like any held call.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::Readable;
use aai_app::plan_first::{PlanFirstMode, PlanScope, TaskPlanFirst};
use aai_core::id::TaskId;
use aai_tools::ApprovalId;
use tauri::State;

/// The option set exactly at `scope` (`null`: inherited from the wider scope).
#[tauri::command]
pub async fn plan_first_get(
    state: State<'_, AppState>,
    scope: PlanScope,
) -> ApiResult<Option<PlanFirstMode>> {
    Ok(state
        .reading(scope.into())
        .await?
        .plan_first_mode(scope)
        .await?)
}

/// Set or (with `null`) remove the option at `scope`.
#[tauri::command]
pub async fn plan_first_set(
    state: State<'_, AppState>,
    scope: PlanScope,
    mode: Option<PlanFirstMode>,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.set_plan_first_mode(&actor, scope, mode).await?)
}

/// Plan-first for one task: the option in force and its plans.
#[tauri::command]
pub async fn task_plan_first(
    state: State<'_, AppState>,
    task_id: TaskId,
) -> ApiResult<TaskPlanFirst> {
    Ok(state
        .reading(Readable::Task(task_id))
        .await?
        .task_plan_first(task_id)
        .await?)
}

/// Store the owner's edited version of a held plan, before approving it.
#[tauri::command]
pub async fn task_plan_edit(
    state: State<'_, AppState>,
    id: ApprovalId,
    text: String,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.edit_task_plan(&actor, id, text).await?)
}
