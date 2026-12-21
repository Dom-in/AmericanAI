//! Tasks: list, board, detail, edits and status changes, all as the owner.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::TaskView;
use aai_app::{Change, Readable};
use aai_core::id::{CompanyId, DepartmentId, EmployeeId, ProjectId, TaskId};
use aai_tasks::{
    Board, ColumnKey, KindSuggestion, MoveOutcome, NewTask, Priority, ProposedAssignment, Task,
    TaskCategory, TaskFilter, TaskPatch, TaskSpec, Transition, TransitionOutcome,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer};
use tauri::State;

#[tauri::command]
pub async fn tasks_list(state: State<'_, AppState>, filter: TaskFilter) -> ApiResult<Vec<Task>> {
    Ok(state
        .reading(Readable::work_of(filter.company))
        .await?
        .tasks
        .list_tasks(&filter)
        .await?)
}

/// The Kanban board: every column with its tasks in manual order.
#[tauri::command]
pub async fn task_board(
    state: State<'_, AppState>,
    company_id: CompanyId,
    project_id: Option<ProjectId>,
) -> ApiResult<Board> {
    Ok(state
        .reading(Readable::CompanyWork(company_id))
        .await?
        .tasks
        .board(company_id, project_id)
        .await?)
}

/// A task with its neighbourhood, timeline, runs, tool calls and approvals.
#[tauri::command]
pub async fn task_get(state: State<'_, AppState>, id: TaskId) -> ApiResult<TaskView> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.task_view_for(&actor, id).await?)
}

#[tauri::command]
pub async fn task_create(state: State<'_, AppState>, task: NewTask) -> ApiResult<Task> {
    Ok(state
        .changing(Change::NewTask(task.company))
        .await?
        .owner_tasks()
        .create_task(task)
        .await?)
}

/// The kind of work a task's title, or else the job title of who does it,
/// speaks of. Fixed rules over the given words: nothing is read or stored.
#[tauri::command]
pub async fn task_kind_suggest(
    state: State<'_, AppState>,
    title: String,
    job: Option<String>,
) -> ApiResult<Option<KindSuggestion>> {
    state.owner.current().await?;
    Ok(aai_tasks::suggest_kind(&title, job.as_deref()))
}

/// Wire form of [`TaskPatch`]: a missing field means "leave unchanged",
/// an explicit `null` on a clearable field means "clear it".
#[derive(Debug, Default, Deserialize)]
pub struct TaskPatchInput {
    pub title: Option<String>,
    pub description: Option<String>,
    pub priority: Option<Priority>,
    pub spec: Option<TaskSpec>,
    #[serde(default, deserialize_with = "present")]
    pub deadline: Option<Option<DateTime<Utc>>>,
    #[serde(default, deserialize_with = "present")]
    pub department: Option<Option<DepartmentId>>,
    pub category: Option<TaskCategory>,
    #[serde(default, deserialize_with = "present")]
    pub responsible_manager: Option<Option<EmployeeId>>,
}

fn present<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

impl From<TaskPatchInput> for TaskPatch {
    fn from(p: TaskPatchInput) -> Self {
        Self {
            title: p.title,
            description: p.description,
            priority: p.priority,
            spec: p.spec,
            deadline: p.deadline,
            department: p.department,
            category: p.category,
            responsible_manager: p.responsible_manager,
            ..Default::default()
        }
    }
}

#[tauri::command]
pub async fn task_update(
    state: State<'_, AppState>,
    id: TaskId,
    patch: TaskPatchInput,
) -> ApiResult<Task> {
    Ok(state
        .changing(Change::Task(id))
        .await?
        .owner_tasks()
        .update_task(id, patch.into())
        .await?)
}

/// Request a status change. The task engine enforces every rule and refuses with its reason.
#[tauri::command]
pub async fn task_transition(
    state: State<'_, AppState>,
    id: TaskId,
    transition: Transition,
) -> ApiResult<TransitionOutcome> {
    let change = Change::status(id, transition.to);
    Ok(state
        .changing(change)
        .await?
        .owner_tasks()
        .transition(id, transition)
        .await?)
}

/// Assign a task. `employee_id: null` removes its assignee.
#[tauri::command]
pub async fn task_assign(
    state: State<'_, AppState>,
    id: TaskId,
    employee_id: Option<EmployeeId>,
) -> ApiResult<Task> {
    let tasks = state.changing(Change::Task(id)).await?.owner_tasks();
    Ok(match employee_id {
        Some(e) => tasks.assign(id, e).await?,
        None => tasks.unassign(id).await?,
    })
}

#[tauri::command]
pub async fn task_add_dependency(
    state: State<'_, AppState>,
    id: TaskId,
    depends_on: TaskId,
) -> ApiResult<Task> {
    Ok(state
        .changing(Change::Task(id))
        .await?
        .owner_tasks()
        .add_dependency(id, depends_on)
        .await?)
}

#[tauri::command]
pub async fn task_remove_dependency(
    state: State<'_, AppState>,
    id: TaskId,
    depends_on: TaskId,
) -> ApiResult<Task> {
    Ok(state
        .changing(Change::Task(id))
        .await?
        .owner_tasks()
        .remove_dependency(id, depends_on)
        .await?)
}

/// Move a task to a board column. A refusal comes back as data (with its
/// reason); a move that would interrupt a working employee is only applied
/// when `interrupt` is true, after the run has been stopped.
#[tauri::command]
pub async fn task_move(
    state: State<'_, AppState>,
    id: TaskId,
    column: ColumnKey,
    interrupt: bool,
) -> ApiResult<MoveOutcome> {
    let change = Change::column(id, &column);
    Ok(state
        .changing(change)
        .await?
        .board_move(id, column, interrupt)
        .await?)
}

/// The scheduler's proposals for Ready, unassigned tasks. Read-only.
#[tauri::command]
pub async fn assignment_proposals(
    state: State<'_, AppState>,
    company_id: CompanyId,
    limit: usize,
) -> ApiResult<Vec<ProposedAssignment>> {
    Ok(state
        .reading(Readable::CompanyWork(company_id))
        .await?
        .assignment_proposals(company_id, limit)
        .await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patch_distinguishes_absent_from_null() {
        let p: TaskPatchInput = serde_json::from_str(r#"{"deadline":null,"title":"x"}"#).unwrap();
        assert_eq!(p.deadline, Some(None), "null clears");
        assert_eq!(p.department, None, "absent leaves unchanged");
        let patch: TaskPatch = p.into();
        assert_eq!(patch.title.as_deref(), Some("x"));
        assert!(patch.milestone.is_none());
    }
}
