//! The review inbox (FG-06): everything waiting on the owner, ranked by a
//! fixed score computed from the record, with what the owner has seen.
//!
//! Deciding here is the same decision as on the approval and review
//! commands: the actor comes from the signed-in session, never from the
//! webview, and `aai-app` passes it to the same approval and review paths
//! after checking the item's fingerprint. Nothing here is registered as a
//! tool, so an agent cannot reach it.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::review_inbox::ReviewInbox;
use aai_app::{ApprovalOutcome, CriterionVerdict};
use aai_core::id::{CompanyId, TaskId};
use aai_tasks::Task;
use aai_tools::ApprovalId;
use tauri::State;

#[tauri::command]
pub async fn review_inbox(
    state: State<'_, AppState>,
    company_id: Option<CompanyId>,
) -> ApiResult<ReviewInbox> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.review_inbox(&actor, company_id).await?)
}

/// Record that the signed-in person looked at the item as `fingerprint`.
#[tauri::command]
pub async fn review_inbox_mark_seen(
    state: State<'_, AppState>,
    key: String,
    fingerprint: String,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .review_inbox_mark_seen(&actor, &key, &fingerprint)
        .await?)
}

/// Allow a held call once, refused if it changed since it was shown.
#[tauri::command]
pub async fn review_inbox_approve(
    state: State<'_, AppState>,
    id: ApprovalId,
    fingerprint: String,
    note: Option<String>,
) -> ApiResult<ApprovalOutcome> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .review_inbox_approve(&actor, id, &fingerprint, note)
        .await?)
}

/// Complete reviewed work, refused if it changed since it was shown.
#[tauri::command]
pub async fn review_inbox_complete(
    state: State<'_, AppState>,
    task_id: TaskId,
    fingerprint: String,
    verified: Vec<CriterionVerdict>,
) -> ApiResult<Task> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .review_inbox_complete(&actor, task_id, &fingerprint, verified)
        .await?)
}
