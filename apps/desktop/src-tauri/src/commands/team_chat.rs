//! The owner's conversations with employees (aai-app team_chat.rs). Every
//! command needs a signed-in person; aai-app checks role and company scope
//! as `employee.message` and audits every message posted.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::team_chat::{ChatList, ChatPage};
use aai_comms::{Message, Page};
use aai_core::id::{EmployeeId, MessageId};
use tauri::State;

#[tauri::command]
pub async fn team_chat_list(state: State<'_, AppState>) -> ApiResult<ChatList> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.team_chat_list(&actor).await?)
}

/// The newest messages, or those before or after one. Marks nothing read.
#[tauri::command]
pub async fn team_chat_page(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
    before: Option<MessageId>,
    after: Option<MessageId>,
    limit: Option<u32>,
) -> ApiResult<ChatPage> {
    let actor = state.owner.current().await?.actor();
    let page = Page {
        before,
        after,
        limit: limit.unwrap_or_default(),
    };
    Ok(state.core.team_chat_page(&actor, employee_id, page).await?)
}

#[tauri::command]
pub async fn team_chat_post(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
    body: String,
) -> ApiResult<Message> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .team_chat_post(&actor, employee_id, &body)
        .await?)
}

/// Returns how many messages are still unread.
#[tauri::command]
pub async fn team_chat_mark_read(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
    upto: MessageId,
) -> ApiResult<u64> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .team_chat_mark_read(&actor, employee_id, upto)
        .await?)
}
