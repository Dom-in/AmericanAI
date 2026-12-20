use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::Readable;
use aai_app::{
    Conversation, ConversationId, ConversationMessage, ConversationThread, NewConversation,
    TurnEvent, TurnRequest,
};
use aai_core::id::AccountId;
use aai_security::Action;
use tauri::State;
use tauri::ipc::Channel;

#[tauri::command]
pub async fn conversations_list(state: State<'_, AppState>) -> ApiResult<Vec<Conversation>> {
    Ok(state
        .reading(Readable::EveryCompany)
        .await?
        .conversations()
        .list()
        .await?)
}

#[tauri::command]
pub async fn conversation_create(
    state: State<'_, AppState>,
    conversation: NewConversation,
) -> ApiResult<Conversation> {
    Ok(state
        .app_action(Action::SettingsChange)
        .await?
        .conversations()
        .create(conversation)
        .await?)
}

#[tauri::command]
pub async fn conversation_get(
    state: State<'_, AppState>,
    id: ConversationId,
) -> ApiResult<ConversationThread> {
    Ok(state
        .reading(Readable::EveryCompany)
        .await?
        .conversation_thread(id)
        .await?)
}

#[tauri::command]
pub async fn conversation_rename(
    state: State<'_, AppState>,
    id: ConversationId,
    title: String,
) -> ApiResult<Conversation> {
    Ok(state
        .app_action(Action::SettingsChange)
        .await?
        .rename_conversation(id, &title)
        .await?)
}

/// Choose the account and model used from the next turn on. Valid at any point in a thread.
#[tauri::command]
pub async fn conversation_set_model(
    state: State<'_, AppState>,
    id: ConversationId,
    account_id: AccountId,
    model_id: String,
) -> ApiResult<Conversation> {
    Ok(state
        .app_action(Action::SettingsChange)
        .await?
        .set_conversation_model(id, account_id, &model_id)
        .await?)
}

#[tauri::command]
pub async fn conversation_delete(state: State<'_, AppState>, id: ConversationId) -> ApiResult<()> {
    Ok(state
        .app_action(Action::SettingsChange)
        .await?
        .delete_conversation(id)
        .await?)
}

/// Run one streamed chat turn. Progress arrives on `on_event`; the command
/// resolves with the persisted assistant message when the turn has ended
/// (completed, failed at the provider, or stopped). It rejects only when the
/// turn could not start, e.g. while the emergency stop is engaged.
#[tauri::command]
pub async fn chat_send(
    state: State<'_, AppState>,
    request: TurnRequest,
    on_event: Channel<TurnEvent>,
) -> ApiResult<ConversationMessage> {
    let actor = state.owner.current().await?.actor();
    let request_id = request.request_id.clone();
    let message = state
        .core
        .run_turn_as(&actor, request, move |event| {
            if let Err(e) = on_event.send(event) {
                tracing::warn!(error = %e, request_id = %request_id, "could not deliver a chat event to the webview");
            }
        })
        .await?;
    Ok(message)
}

/// Stop a running turn. `false` means it was not running (it may have just finished).
#[tauri::command]
pub fn chat_cancel(state: State<'_, AppState>, request_id: String) -> bool {
    state.core.cancel_turn(&request_id)
}
