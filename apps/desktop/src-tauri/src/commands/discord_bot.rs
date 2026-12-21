//! The owner's Discord bot (aai-ownerlink through `aai_app::discord_bot`).
//!
//! Desk only: none of these can be reached from Discord. Everything that
//! changes who is heard or where answers go takes the signed-in person's
//! actor, and the link lets only the owner through. Pausing, and keeping
//! answers out of a channel, are open to everyone. The token is sent here once and kept only
//! in the OS credential store.

use super::ownerlink::api;
use crate::desk_phone::PhoneLinkState;
use crate::error::ApiResult;
use crate::state::AppState;
use aai_core::CoreError;
use aai_ownerlink::PairingCode;
use aai_ownerlink::discord::{DiscordLink, DiscordStatus};
use aai_ownerlink::store::StoredEvent;
use aai_security::Action;
use std::sync::Arc;
use tauri::State;

const MAX_EVENTS: i64 = 200;

type Phone<'a> = State<'a, PhoneLinkState>;

fn link<'a>(state: &'a Phone<'_>) -> ApiResult<&'a Arc<DiscordLink>> {
    match &state.discord {
        Ok(b) => Ok(b.link()),
        Err(why) => {
            Err(CoreError::Internal(format!("the Discord bot is unavailable: {why}")).into())
        }
    }
}

#[tauri::command]
pub async fn discord_bot_status(
    state: State<'_, AppState>,
    phone: Phone<'_>,
) -> ApiResult<DiscordStatus> {
    state.app_action(Action::DeviceView).await?;
    link(&phone)?.status().await.map_err(api)
}

/// Check the token with Discord and keep it in the OS credential store.
#[tauri::command]
pub async fn discord_bot_setup(
    state: State<'_, AppState>,
    phone: Phone<'_>,
    token: String,
) -> ApiResult<DiscordStatus> {
    let actor = state.owner.current().await?.actor();
    let l = link(&phone)?;
    l.set_up(&actor, &token).await.map_err(api)?;
    l.status().await.map_err(api)
}

#[tauri::command]
pub async fn discord_bot_add_person(
    state: State<'_, AppState>,
    phone: Phone<'_>,
    user_id: String,
    label: String,
) -> ApiResult<DiscordStatus> {
    let actor = state.owner.current().await?.actor();
    let l = link(&phone)?;
    l.add_person(&actor, &user_id, &label).await.map_err(api)?;
    l.status().await.map_err(api)
}

#[tauri::command]
pub async fn discord_bot_remove_person(
    state: State<'_, AppState>,
    phone: Phone<'_>,
    user_id: String,
) -> ApiResult<DiscordStatus> {
    let actor = state.owner.current().await?.actor();
    let l = link(&phone)?;
    l.remove_person(&actor, &user_id).await.map_err(api)?;
    l.status().await.map_err(api)
}

#[tauri::command]
pub async fn discord_bot_pair(
    state: State<'_, AppState>,
    phone: Phone<'_>,
) -> ApiResult<PairingCode> {
    let actor = state.owner.current().await?.actor();
    link(&phone)?.begin_pairing(&actor).await.map_err(api)
}

#[tauri::command]
pub async fn discord_bot_cancel_pairing(
    state: State<'_, AppState>,
    phone: Phone<'_>,
) -> ApiResult<DiscordStatus> {
    let actor = state.owner.current().await?.actor();
    let l = link(&phone)?;
    l.cancel_pairing(&actor).await.map_err(api)?;
    l.status().await.map_err(api)
}

#[tauri::command]
pub async fn discord_bot_add_channel(
    state: State<'_, AppState>,
    phone: Phone<'_>,
    channel_id: String,
) -> ApiResult<DiscordStatus> {
    let actor = state.owner.current().await?.actor();
    let l = link(&phone)?;
    l.add_channel(&actor, &channel_id).await.map_err(api)?;
    l.status().await.map_err(api)
}

/// Whether answers are written into the channel, for everyone in it.
#[tauri::command]
pub async fn discord_bot_set_details(
    state: State<'_, AppState>,
    phone: Phone<'_>,
    channel_id: String,
    details: bool,
) -> ApiResult<DiscordStatus> {
    let actor = state.owner.current().await?.actor();
    let l = link(&phone)?;
    l.set_channel_details(&actor, &channel_id, details)
        .await
        .map_err(api)?;
    l.status().await.map_err(api)
}

#[tauri::command]
pub async fn discord_bot_remove_channel(
    state: State<'_, AppState>,
    phone: Phone<'_>,
    channel_id: String,
) -> ApiResult<DiscordStatus> {
    let actor = state.owner.current().await?.actor();
    let l = link(&phone)?;
    l.remove_channel(&actor, &channel_id).await.map_err(api)?;
    l.status().await.map_err(api)
}

/// Let one confirmed account decide approvals in its direct messages with the
/// bot (`user_id`), or nobody (`None`, the default). Choosing needs the
/// owner; turning it off is open to everyone.
#[tauri::command]
pub async fn discord_bot_set_approver(
    state: State<'_, AppState>,
    phone: Phone<'_>,
    user_id: Option<String>,
) -> ApiResult<DiscordStatus> {
    let l = link(&phone)?;
    match user_id {
        Some(id) => {
            let actor = state.owner.current().await?.actor();
            l.set_approver(&actor, &id).await.map_err(api)?;
        }
        None => l.approvals_off().await.map_err(api)?,
    }
    l.status().await.map_err(api)
}

#[tauri::command]
pub async fn discord_bot_pause(phone: Phone<'_>) -> ApiResult<DiscordStatus> {
    let l = link(&phone)?;
    l.pause().await.map_err(api)?;
    l.status().await.map_err(api)
}

#[tauri::command]
pub async fn discord_bot_resume(
    state: State<'_, AppState>,
    phone: Phone<'_>,
) -> ApiResult<DiscordStatus> {
    let actor = state.owner.current().await?.actor();
    let l = link(&phone)?;
    l.resume(&actor).await.map_err(api)?;
    l.status().await.map_err(api)
}

/// Delete the token, the people and the channels. Needs `confirmed: true`.
#[tauri::command]
pub async fn discord_bot_disable(
    state: State<'_, AppState>,
    phone: Phone<'_>,
    confirmed: bool,
) -> ApiResult<DiscordStatus> {
    let actor = state.owner.current().await?.actor();
    let l = link(&phone)?;
    l.disable(&actor, confirmed).await.map_err(api)?;
    l.status().await.map_err(api)
}

/// Recent events, newest first. Never what was written.
#[tauri::command]
pub async fn discord_bot_events(
    state: State<'_, AppState>,
    phone: Phone<'_>,
    limit: i64,
) -> ApiResult<Vec<StoredEvent>> {
    state.app_action(Action::DeviceView).await?;
    link(&phone)?
        .events(limit.clamp(1, MAX_EVENTS))
        .await
        .map_err(api)
}
