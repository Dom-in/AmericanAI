//! Files attached to messages (aai-app attachments). Every command needs a
//! signed-in person; aai-app recognises files by content and enforces the
//! limits. No path crosses this boundary in either direction: the webview
//! hands over bytes and gets an id.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::ConversationId;
use aai_app::attachments::{
    AddedAttachment, AttachmentCheck, AttachmentContent, AttachmentId, MessageAttachment,
};
use aai_core::id::AccountId;
use tauri::State;

/// `data` is base64.
#[tauri::command]
pub async fn attachment_add(
    state: State<'_, AppState>,
    name: String,
    data: String,
) -> ApiResult<AddedAttachment> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.attachment_add(&actor, &name, &data).await?)
}

/// Take back a file that was not sent yet.
#[tauri::command]
pub async fn attachment_remove(state: State<'_, AppState>, id: AttachmentId) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.attachment_remove(&actor, id).await?)
}

#[tauri::command]
pub async fn attachment_open(
    state: State<'_, AppState>,
    id: AttachmentId,
) -> ApiResult<AttachmentContent> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.attachment_open(&actor, id).await?)
}

#[tauri::command]
pub async fn conversation_attachments(
    state: State<'_, AppState>,
    conversation_id: ConversationId,
) -> ApiResult<Vec<MessageAttachment>> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .conversation_attachments(&actor, conversation_id)
        .await?)
}

/// Where the files would go and whether the model can take them. Sends nothing.
#[tauri::command]
pub async fn attachments_check(
    state: State<'_, AppState>,
    ids: Vec<AttachmentId>,
    account_id: AccountId,
    model_id: String,
    conversation_id: Option<ConversationId>,
) -> ApiResult<AttachmentCheck> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .attachments_check(&actor, &ids, account_id, &model_id, conversation_id)
        .await?)
}
