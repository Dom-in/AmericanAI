//! The owner's phone link and Discord bot: the parts that need Tauri.
//!
//! * [`DeskActors`] gives a verified phone decision the owner's actor
//!   through the session authority this process holds, and a Discord
//!   command one that may do less.
//! * [`PhoneLinkState`] is managed next to `AppState`; its loops stop on exit.

use crate::state::AppState;
use aai_app::AppCore;
use aai_app::discord_bot::DiscordBot;
use aai_app::phone_link::{ActorFuture, ChannelActors, PhoneLink};
use aai_security::Actor;
use std::sync::Arc;
use tauri::{AppHandle, Manager};

pub struct PhoneLinkState {
    /// `Err` when the HTTP client could not be built; the reason is kept.
    pub link: Result<PhoneLink, String>,
    /// The same for the Discord bot.
    pub discord: Result<DiscordBot, String>,
}

/// Build the link, start its loops (idle until the owner sets it up) and hand it to Tauri.
/// With `run` false (a safe start) the loops are not started.
pub fn start(app: &tauri::App, core: &AppCore, run: bool) {
    let actors = Arc::new(DeskActors {
        app: app.handle().clone(),
    });
    let link = core.phone_link(actors.clone());
    let discord = core.discord_bot(actors);
    match &link {
        Ok(l) if run => tauri::async_runtime::block_on(l.start(core)),
        Ok(_) => tracing::info!("safe start: the phone link is not started"),
        Err(e) => tracing::error!(error = %e, "the phone link could not be prepared"),
    }
    match &discord {
        Ok(b) if run => tauri::async_runtime::block_on(b.start(core)),
        Ok(_) => tracing::info!("safe start: the Discord bot is not started"),
        Err(e) => tracing::error!(error = %e, "the Discord bot could not be prepared"),
    }
    app.manage(PhoneLinkState { link, discord });
}

/// Stop the phone link loops on exit.
pub async fn shutdown(app: &AppHandle) {
    let Some(state) = app.try_state::<PhoneLinkState>() else {
        return;
    };
    if let Ok(link) = &state.link {
        link.shutdown().await;
    }
    if let Ok(bot) = &state.discord {
        bot.shutdown().await;
    }
}

/// The owner's actor for one phone decision, from this process's session authority.
struct DeskActors {
    app: AppHandle,
}

impl ChannelActors for DeskActors {
    fn actor(
        &self,
        channel: String,
        sender_hash: String,
    ) -> ActorFuture<'_, Result<Actor, String>> {
        Box::pin(async move {
            let state = self
                .app
                .try_state::<AppState>()
                .ok_or_else(|| "the app is still starting".to_string())?;
            state
                .owner
                .owner_channel_actor(&channel, &sender_hash)
                .await
                .map_err(|e| e.message)
        })
    }

    fn chat_actor(
        &self,
        chat: String,
        sender_hash: String,
    ) -> ActorFuture<'_, Result<Actor, String>> {
        Box::pin(async move {
            let state = self
                .app
                .try_state::<AppState>()
                .ok_or_else(|| "the app is still starting".to_string())?;
            state
                .owner
                .owner_chat_actor(&chat, &sender_hash)
                .await
                .map_err(|e| e.message)
        })
    }

    fn end(&self, actor: Actor) -> ActorFuture<'_, ()> {
        Box::pin(async move {
            if let Some(state) = self.app.try_state::<AppState>()
                && let Err(e) = state.owner.end_owner_channel_actor(&actor).await
            {
                tracing::error!(error = %e, "the phone decision session could not be ended; it expires on its own");
            }
        })
    }

    /// Locked at the desk (or still starting): phone decisions are refused.
    fn is_locked(&self) -> bool {
        self.app
            .try_state::<AppState>()
            .is_none_or(|state| state.owner.is_locked())
    }
}
