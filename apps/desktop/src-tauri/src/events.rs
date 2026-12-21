//! Bridges the in-process event bus to the webview.

use aai_core::EventBus;
use tauri::{AppHandle, Emitter};
use tokio::sync::broadcast::error::RecvError;

/// Every domain event, as published.
pub const EVENT: &str = "aai://event";
/// The forwarder fell behind and events were dropped; the UI should refetch everything.
pub const EVENTS_LAGGED: &str = "aai://events-lagged";

pub fn forward(app: AppHandle, bus: &EventBus) {
    let mut rx = bus.subscribe();
    tauri::async_runtime::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(event) => {
                    if let Err(e) = app.emit(EVENT, &event) {
                        tracing::warn!(error = %e, kind = ?event.kind, "could not forward event to the webview");
                    }
                }
                Err(RecvError::Lagged(missed)) => {
                    tracing::warn!(
                        missed,
                        "event forwarder lagged; asking the UI to resynchronise"
                    );
                    if let Err(e) = app.emit(EVENTS_LAGGED, missed) {
                        tracing::warn!(error = %e, "could not notify the webview of dropped events");
                    }
                }
                Err(RecvError::Closed) => break,
            }
        }
    });
}

/// A notification was delivered to the owner; the UI refreshes its notification centre.
pub const NOTIFICATION: &str = "aai://notification";

pub fn forward_notifications(app: AppHandle, notifications: &aai_comms::NotificationService) {
    let mut rx = notifications.subscribe();
    tauri::async_runtime::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(delivery) => {
                    if let Err(e) = app.emit(NOTIFICATION, &delivery.notification) {
                        tracing::warn!(error = %e, "could not forward a notification to the webview");
                    }
                }
                // The centre re-reads the list on any signal, so a gap needs no more than one.
                Err(RecvError::Lagged(_)) => {
                    let _ = app.emit(EVENTS_LAGGED, 0u64);
                }
                Err(RecvError::Closed) => break,
            }
        }
    });
}

/// Each message the main assistant or the owner writes in an assistant
/// conversation (confirmations, reports...), as it is written.
pub const ASSISTANT_MESSAGE: &str = "aai://assistant-message";

pub fn forward_assistant(app: AppHandle, assistant: &aai_assistant::Assistant) {
    let mut rx = assistant.subscribe();
    tauri::async_runtime::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(message) => {
                    if let Err(e) = app.emit(ASSISTANT_MESSAGE, &message) {
                        tracing::warn!(error = %e, "could not forward an assistant message to the webview");
                    }
                }
                // The thread is re-read after every send and on every work
                // event; a missed message shows up there.
                Err(RecvError::Lagged(missed)) => {
                    tracing::warn!(missed, "assistant message forwarder lagged");
                }
                Err(RecvError::Closed) => break,
            }
        }
    });
}

/// Text added to a chat answer an external agent program is writing.
pub const TEAM_CHAT_DELTA: &str = "aai://team-chat-delta";

pub fn forward_team_chat(app: AppHandle, core: &aai_app::AppCore) {
    let mut rx = core.team_chat_deltas();
    tauri::async_runtime::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(delta) => {
                    if let Err(e) = app.emit(TEAM_CHAT_DELTA, &delta) {
                        tracing::warn!(error = %e, "could not forward a chat answer to the webview");
                    }
                }
                // The whole text so far is in the conversation page.
                Err(RecvError::Lagged(missed)) => {
                    tracing::warn!(missed, "chat answer forwarder lagged");
                }
                Err(RecvError::Closed) => break,
            }
        }
    });
}

/// The microphone's loudness and end, and speech downloads. Never the words.
pub const VOICE: &str = "aai://voice";

pub fn forward_voice(app: AppHandle, voice: &aai_app::voice::VoiceService) {
    let mut rx = voice.subscribe();
    tauri::async_runtime::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(event) => {
                    if let Err(e) = app.emit(VOICE, &event) {
                        tracing::warn!(error = %e, "could not forward a voice event to the webview");
                    }
                }
                // Mostly loudness; the screen reads the rest again when it needs it.
                Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => break,
            }
        }
    });
}

/// Something was written or changed in a conversation or channel; the
/// Communication page reads again. Carries nothing: these messages are kept
/// off the event bus, where an automation could answer its own post.
pub const COMMUNICATION_CHANGED: &str = "aai://communication-changed";

pub fn forward_communication(app: AppHandle, core: &aai_app::AppCore) {
    use aai_comms::CommsEvent as E;
    let mut rx = core.comms.subscribe();
    tauri::async_runtime::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(E::InboxItemAdded(_) | E::PresenceChanged(_)) => {}
                Ok(
                    E::MessagePosted(_)
                    | E::MessageEdited(_)
                    | E::MessageDeleted { .. }
                    | E::ChannelCreated(_)
                    | E::ChannelUpdated(_),
                )
                | Err(RecvError::Lagged(_)) => {
                    if let Err(e) = app.emit(COMMUNICATION_CHANGED, ()) {
                        tracing::warn!(error = %e, "could not tell the webview about a message");
                    }
                }
                Err(RecvError::Closed) => break,
            }
        }
    });
}
