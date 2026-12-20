//! The owner's conversations with employees (aai-app team_chat.rs). Every
//! command needs a signed-in person; aai-app checks role and company scope
//! as `employee.message` and audits every message posted.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::team_chat::{ChatList, ChatPage, ChatRunView};
use aai_comms::{Message, Page};
use aai_core::id::{EmployeeId, MessageId, RunId};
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

/// Send the messages that are on hold. Returns how many; refused with the
/// reason while they still may not go out.
#[tauri::command]
pub async fn team_chat_send_held(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
) -> ApiResult<usize> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.team_chat_send_held(&actor, employee_id).await?)
}

/// Allow the employee's external agent program to answer in the chat, then
/// send what was held. Only from a button that says so.
#[tauri::command]
pub async fn team_chat_allow(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
) -> ApiResult<usize> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.team_chat_allow(&actor, employee_id).await?)
}

/// Change a message the employee has not read yet. Refused once it was read.
#[tauri::command]
pub async fn team_chat_edit(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
    message_id: MessageId,
    body: String,
) -> ApiResult<Message> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .team_chat_edit(&actor, employee_id, message_id, &body)
        .await?)
}

/// Remove a message the employee has not read yet.
#[tauri::command]
pub async fn team_chat_remove(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
    message_id: MessageId,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .team_chat_remove(&actor, employee_id, message_id)
        .await?)
}

/// Stop the reply in progress. Messages not read yet are put on hold.
#[tauri::command]
pub async fn team_chat_stop(state: State<'_, AppState>, employee_id: EmployeeId) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.team_chat_stop(&actor, employee_id).await?)
}

/// What a run did: calls, plan, held actions and delegated work.
#[tauri::command]
pub async fn team_chat_run(state: State<'_, AppState>, run_id: RunId) -> ApiResult<ChatRunView> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.team_chat_run(&actor, run_id).await?)
}

/// Whether a message starts a run of an employee who is not working.
#[tauri::command]
pub async fn team_chat_wakes(state: State<'_, AppState>) -> ApiResult<bool> {
    state.owner.current().await?;
    Ok(state.core.team_chat_wakes().await?)
}

#[tauri::command]
pub async fn team_chat_set_wakes(state: State<'_, AppState>, on: bool) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.set_team_chat_wakes(&actor, on).await?)
}
