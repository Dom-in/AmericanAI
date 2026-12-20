//! Decisions only the owner makes: tool approvals and completion reviews.
//!
//! These commands are the only callers of the approval methods on `AppCore`.
//! Nothing here is registered as a tool, so an agent cannot reach them.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::{ApprovalOutcome, ApprovalView, CriterionVerdict, TaskView};
use aai_core::id::{CompanyId, TaskId};
use aai_tasks::Task;
use aai_tools::ApprovalId;
use tauri::State;

#[tauri::command]
pub async fn approvals_pending(
    state: State<'_, AppState>,
    company_id: Option<CompanyId>,
) -> ApiResult<Vec<ApprovalView>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.approvals_pending_for(&actor, company_id).await?)
}

#[tauri::command]
pub async fn approvals_decided(
    state: State<'_, AppState>,
    company_id: Option<CompanyId>,
    limit: usize,
) -> ApiResult<Vec<ApprovalView>> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .approvals_decided_for(&actor, company_id, limit)
        .await?)
}

/// Approve a held tool call as the signed-in human. The actor comes from the
/// session held by the command layer, never from the webview. It runs exactly
/// once and the employee continues.
#[tauri::command]
pub async fn approval_approve(
    state: State<'_, AppState>,
    id: ApprovalId,
    note: Option<String>,
) -> ApiResult<ApprovalOutcome> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.approve_tool_call(&actor, id, note).await?)
}

/// Reject a held tool call as the signed-in human. It can never run.
#[tauri::command]
pub async fn approval_reject(
    state: State<'_, AppState>,
    id: ApprovalId,
    reason: Option<String>,
) -> ApiResult<ApprovalOutcome> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.reject_tool_call(&actor, id, reason).await?)
}

/// Tasks awaiting review, with acceptance criteria and evidence.
#[tauri::command]
pub async fn reviews_pending(
    state: State<'_, AppState>,
    company_id: Option<CompanyId>,
) -> ApiResult<Vec<TaskView>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.reviews_pending_for(&actor, company_id).await?)
}

/// Record the owner's verification of the listed criteria and complete the
/// task, as the signed-in human: authorised and audited by `aai-security`.
#[tauri::command]
pub async fn review_complete(
    state: State<'_, AppState>,
    task_id: TaskId,
    verified: Vec<CriterionVerdict>,
) -> ApiResult<Task> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .review_complete(&actor, task_id, verified)
        .await?)
}

/// Send reviewed work back with feedback, as the signed-in human: authorised and audited.
#[tauri::command]
pub async fn review_send_back(
    state: State<'_, AppState>,
    task_id: TaskId,
    feedback: String,
    restart: bool,
) -> ApiResult<Task> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .review_send_back(&actor, task_id, &feedback, restart)
        .await?)
}
