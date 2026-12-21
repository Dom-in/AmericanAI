//! The Communication page: channels, announcements and the record of what
//! was written (aai-app team_chat/record.rs and channels.rs). Every command
//! needs a signed-in person; aai-app checks role and company scope as
//! `employee.message` and puts every change on record.

use crate::error::ApiResult;
use crate::state::AppState;
use aai_app::team_chat::{
    ChannelDraft, RecordConversation, RecordHits, RecordList, RecordQuery, RecordThread,
};
use aai_comms::{Message, RecordPage};
use aai_core::id::{ChannelId, CompanyId, MessageId};
use serde::Deserialize;
use tauri::State;

/// Where to read a conversation from; the newest messages when left out.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(tag = "at", content = "message_id", rename_all = "snake_case")]
pub enum PageAt {
    Before(MessageId),
    After(MessageId),
    /// The page that ends with this message.
    UpTo(MessageId),
}

impl From<PageAt> for RecordPage {
    fn from(at: PageAt) -> Self {
        match at {
            PageAt::Before(id) => Self::Before(id),
            PageAt::After(id) => Self::After(id),
            PageAt::UpTo(id) => Self::UpTo(id),
        }
    }
}

#[tauri::command]
pub async fn communication_list(
    state: State<'_, AppState>,
    query: RecordQuery,
) -> ApiResult<RecordList> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.communication_list(&actor, &query).await?)
}

/// Part of one conversation. Marks nothing read.
#[tauri::command]
pub async fn communication_page(
    state: State<'_, AppState>,
    channel_id: ChannelId,
    page: Option<PageAt>,
) -> ApiResult<RecordThread> {
    let actor = state.owner.current().await?.actor();
    let page = page.map_or(RecordPage::Latest, Into::into);
    Ok(state
        .core
        .communication_page(&actor, channel_id, page, None)
        .await?)
}

#[tauri::command]
pub async fn communication_search(
    state: State<'_, AppState>,
    text: String,
    query: RecordQuery,
    before: Option<MessageId>,
) -> ApiResult<RecordHits> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .communication_search(&actor, &text, &query, before)
        .await?)
}

#[tauri::command]
pub async fn communication_mark_read(
    state: State<'_, AppState>,
    channel_id: ChannelId,
    upto: MessageId,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .communication_mark_read(&actor, channel_id, upto)
        .await?)
}

/// Write in a channel or the announcements. Starts no work.
#[tauri::command]
pub async fn channel_post(
    state: State<'_, AppState>,
    channel_id: ChannelId,
    body: String,
) -> ApiResult<Message> {
    let actor = state.owner.current().await?.actor();
    Ok(state.core.channel_post(&actor, channel_id, &body).await?)
}

/// Tell everyone who works in a company something. Starts no work.
#[tauri::command]
pub async fn channel_announce(
    state: State<'_, AppState>,
    company_id: CompanyId,
    body: String,
) -> ApiResult<Message> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .channel_announce(&actor, company_id, &body)
        .await?)
}

#[tauri::command]
pub async fn channel_create(
    state: State<'_, AppState>,
    company_id: CompanyId,
    draft: ChannelDraft,
) -> ApiResult<RecordConversation> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .channel_create(&actor, company_id, &draft)
        .await?)
}

#[tauri::command]
pub async fn channel_update(
    state: State<'_, AppState>,
    channel_id: ChannelId,
    draft: ChannelDraft,
) -> ApiResult<RecordConversation> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .channel_update(&actor, channel_id, &draft)
        .await?)
}

#[tauri::command]
pub async fn channel_set_archived(
    state: State<'_, AppState>,
    channel_id: ChannelId,
    archived: bool,
) -> ApiResult<()> {
    let actor = state.owner.current().await?.actor();
    Ok(state
        .core
        .channel_set_archived(&actor, channel_id, archived)
        .await?)
}
