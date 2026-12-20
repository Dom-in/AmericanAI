//! Lessons employees learned from reviews. Reading is open to the webview;
//! deleting a lesson and switching learning on or off are human decisions,
//! made as the signed-in session and audited by `AppCore`.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::Readable;
use aai_app::learning::{Lesson, MemoryId, ReviewStats};
use aai_core::id::EmployeeId;
use tauri::State;

/// The employee's lessons, strongest first, with where each came from.
#[tauri::command]
pub async fn employee_lessons(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
) -> ApiResult<Vec<Lesson>> {
    Ok(state
        .reading(Readable::Employee(employee_id))
        .await?
        .employee_lessons(employee_id)
        .await?)
}

/// First-pass acceptance and send-backs per week, from recorded task history.
#[tauri::command]
pub async fn employee_review_stats(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
) -> ApiResult<ReviewStats> {
    Ok(state
        .reading(Readable::Employee(employee_id))
        .await?
        .employee_review_stats(employee_id)
        .await?)
}

#[tauri::command]
pub async fn lesson_delete(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
    lesson_id: MemoryId,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .lesson_delete(&actor, employee_id, lesson_id)
        .await?)
}

#[tauri::command]
pub async fn learning_set_enabled(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
    enabled: bool,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .learning_set_enabled(&actor, employee_id, enabled)
        .await?)
}
