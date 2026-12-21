//! Pin or archive a conversation, mark one unread and answer a quoted
//! passage (aai-app team_chat/tools.rs, archive.rs and lessons.rs). Every command needs a signed-in person; aai-app
//! checks role and company scope as `employee.message`.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::learned::LearnedId;
use aai_app::team_chat::{ChatLessons, ChatQuote};
use aai_comms::Message;
use aai_core::id::{EmployeeId, MessageId, TaskId};
use tauri::State;

#[tauri::command]
pub async fn team_chat_pins(state: State<'_, AppState>) -> ApiResult<Vec<EmployeeId>> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.team_chat_pins(&actor).await?)
}

/// Returns the pins as they are afterwards.
#[tauri::command]
pub async fn team_chat_set_pinned(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
    pinned: bool,
) -> ApiResult<Vec<EmployeeId>> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .team_chat_set_pinned(&actor, employee_id, pinned)
        .await?)
}

/// Archive the conversation for the signed-in person, or bring it back.
#[tauri::command]
pub async fn team_chat_set_archived(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
    archived: bool,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .team_chat_set_archived(&actor, employee_id, archived)
        .await?)
}

/// Returns how many messages are unread now.
#[tauri::command]
pub async fn team_chat_mark_unread(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
    from: Option<MessageId>,
) -> ApiResult<u64> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .team_chat_mark_unread(&actor, employee_id, from)
        .await?)
}

#[tauri::command]
pub async fn team_chat_reply(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
    body: String,
    quote: ChatQuote,
) -> ApiResult<Message> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .team_chat_reply(&actor, employee_id, &body, &quote)
        .await?)
}

/// Which messages to this employee can become a lesson.
#[tauri::command]
pub async fn chat_lessons(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
) -> ApiResult<ChatLessons> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.chat_lessons(&actor, employee_id).await?)
}

/// Keep the owner's own message as a lesson, in the words they saved.
#[tauri::command]
pub async fn chat_lesson_add(
    state: State<'_, AppState>,
    employee_id: EmployeeId,
    message_id: MessageId,
    task_id: TaskId,
    text: String,
) -> ApiResult<LearnedId> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .chat_lesson_add(&actor, employee_id, message_id, task_id, &text)
        .await?)
}
