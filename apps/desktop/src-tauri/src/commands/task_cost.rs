//! A task's estimated cost before it runs and its spend while it runs
//! (`aai_app::task_cost`). Reading only.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::Readable;
use aai_app::task_cost::{CostPreview, SpendMeter};
use aai_core::id::TaskId;
use tauri::State;

/// The model the task's run would start on, its known price and an
/// estimated cost range with its basis. No price: no range.
#[tauri::command]
pub async fn task_cost_preview(
    state: State<'_, AppState>,
    task_id: TaskId,
) -> ApiResult<CostPreview> {
    Ok(state
        .reading(Readable::Task(task_id))
        .await?
        .task_cost_preview(task_id)
        .await?)
}

/// What the task's model requests have recorded, with the caps that apply.
#[tauri::command]
pub async fn task_spend_meter(
    state: State<'_, AppState>,
    task_id: TaskId,
) -> ApiResult<SpendMeter> {
    Ok(state
        .reading(Readable::Task(task_id))
        .await?
        .task_spend_meter(task_id)
        .await?)
}
