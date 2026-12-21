//! Lessons employees learned from reviews. Reading is open to the webview;
//! deleting a lesson and switching learning on or off are human decisions,
//! made as the signed-in session and audited by `AppCore`. So are the
//! owner's corrections and deletions in the employee's memory.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::Readable;
use aai_app::employee_memory::{EmployeeMemory, EmployeeMemoryItem, MemoryEdit};
use aai_app::learned::{CompanyLearning, LearnedDecision, LearnedId, LearnedItem};
use aai_app::learning::{Lesson, MemoryId, ReviewStats};
use aai_core::id::{CompanyId, EmployeeId, TaskId};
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

/// Everything the employee keeps in its own memory, newest first.
#[tauri::command]
pub async fn employee_memory(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
) -> ApiResult<EmployeeMemory> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.employee_memory(&actor, employee_id).await?)
}

/// Correct one memory's title or text.
#[tauri::command]
pub async fn employee_memory_update(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
    memory_id: MemoryId,
    edit: MemoryEdit,
) -> ApiResult<EmployeeMemoryItem> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .employee_memory_update(&actor, employee_id, memory_id, edit)
        .await?)
}

/// Delete one memory for good.
#[tauri::command]
pub async fn employee_memory_delete(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
    memory_id: MemoryId,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .employee_memory_delete(&actor, employee_id, memory_id)
        .await?)
}

/// Delete everything the employee keeps in its own memory. Returns how many.
#[tauri::command]
pub async fn employee_memory_forget_all(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
) -> ApiResult<u64> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .employee_memory_forget_all(&actor, employee_id)
        .await?)
}

/// What a company's employees have learned, what went wrong, and whether
/// lessons helped.
#[tauri::command]
pub async fn company_learning(
    state: State<'_, AppState>,
    company_id: CompanyId,
) -> ApiResult<CompanyLearning> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.company_learning(&actor, company_id).await?)
}

/// What was learned from one task.
#[tauri::command]
pub async fn task_learned(
    state: State<'_, AppState>,
    task_id: TaskId,
) -> ApiResult<Vec<LearnedItem>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.task_learned(&actor, task_id).await?)
}

/// Keep, change, forget, or take the latest step back.
#[tauri::command]
pub async fn learned_decide(
    state: State<'_, AppState>,
    id: LearnedId,
    decision: LearnedDecision,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.learned_decide(&actor, id, decision).await?)
}
