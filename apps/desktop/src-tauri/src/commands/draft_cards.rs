//! Draft cards: the owner changes the outgoing text of a held call (pull
//! request text, a comment, a message) while approving it.
//!
//! The same decision as `approval_approve`: the actor comes from the
//! signed-in session, never from the webview, and `aai-app` checks the edited
//! call again before it is approved. Nothing here is registered as a tool, so
//! an agent cannot reach it.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::ApprovalOutcome;
use aai_app::draft_cards::{DraftApproval, DraftCard, DraftEdit};
use aai_tools::ApprovalId;
use tauri::State;

/// The text of a held call the owner may change. No fields for most calls.
#[tauri::command]
pub async fn draft_card(state: State<'_, AppState>, id: ApprovalId) -> ApiResult<DraftCard> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.draft_card(&actor, id).await?)
}

/// Approve a held call with the owner's text and run it once.
#[tauri::command]
pub async fn draft_card_approve(
    state: State<'_, AppState>,
    id: ApprovalId,
    approval: DraftApproval,
) -> ApiResult<ApprovalOutcome> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.approve_with_edits(&actor, id, approval).await?)
}

/// Text before and after, for those of `ids` the owner edited.
#[tauri::command]
pub async fn draft_edits(
    state: State<'_, AppState>,
    ids: Vec<ApprovalId>,
) -> ApiResult<Vec<DraftEdit>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.draft_edits(&actor, &ids).await?)
}
