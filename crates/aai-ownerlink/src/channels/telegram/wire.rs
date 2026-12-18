//! Telegram Bot API wire types, only the fields we use.
//! Reference: <https://core.telegram.org/bots/api>.

use crate::channel::{InboundEvent, InboundKind, MessageRef, SenderIdentity};
use crate::error::ChannelError;
use serde::Deserialize;

/// Every response: `{"ok": true, "result": ...}` or
/// `{"ok": false, "error_code": n, "description": "...", "parameters": {...}}`
/// (<https://core.telegram.org/bots/api#making-requests>).
#[derive(Debug, Deserialize)]
pub struct Envelope<T> {
    pub ok: bool,
    #[serde(default = "none")]
    pub result: Option<T>,
    pub error_code: Option<u16>,
    pub description: Option<String>,
    pub parameters: Option<ResponseParameters>,
}

fn none<T>() -> Option<T> {
    None
}

/// <https://core.telegram.org/bots/api#responseparameters>
#[derive(Debug, Deserialize)]
pub struct ResponseParameters {
    pub retry_after: Option<u64>,
}

/// <https://core.telegram.org/bots/api#update>
#[derive(Debug, Deserialize)]
pub struct Update {
    pub update_id: i64,
    pub message: Option<Message>,
    pub callback_query: Option<CallbackQuery>,
}

/// <https://core.telegram.org/bots/api#message>
#[derive(Debug, Deserialize)]
pub struct Message {
    pub from: Option<User>,
    pub chat: Chat,
    pub text: Option<String>,
}

/// <https://core.telegram.org/bots/api#user>
#[derive(Debug, Deserialize)]
pub struct User {
    pub id: i64,
    #[serde(default)]
    pub is_bot: bool,
}

/// <https://core.telegram.org/bots/api#chat>
#[derive(Debug, Deserialize)]
pub struct Chat {
    pub id: i64,
    #[serde(rename = "type")]
    pub kind: String,
}

/// <https://core.telegram.org/bots/api#callbackquery>
#[derive(Debug, Deserialize)]
pub struct CallbackQuery {
    pub id: String,
    pub from: User,
    /// `MaybeInaccessibleMessage`: both forms carry `message_id` and `chat`.
    pub message: Option<CallbackMessage>,
    pub data: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CallbackMessage {
    pub message_id: i64,
    pub chat: Chat,
}

/// The part of a sent `Message` we keep.
#[derive(Debug, Deserialize)]
pub struct SentMessage {
    pub message_id: i64,
}

/// Map an update to a channel-neutral event. Updates from bots are dropped.
pub fn to_event(u: Update) -> Option<InboundEvent> {
    if let Some(m) = u.message {
        let from = m.from?;
        if from.is_bot {
            return None;
        }
        let kind = match m.text {
            Some(t) => InboundKind::Text(t),
            None => InboundKind::Other,
        };
        return Some(InboundEvent {
            cursor: u.update_id,
            sender: SenderIdentity {
                chat_id: m.chat.id.to_string(),
                user_id: from.id.to_string(),
                private_chat: m.chat.kind == "private",
            },
            kind,
        });
    }
    if let Some(q) = u.callback_query {
        if q.from.is_bot {
            return None;
        }
        let (chat_id, private_chat, message) = match q.message {
            Some(m) => (
                m.chat.id.to_string(),
                m.chat.kind == "private",
                Some(MessageRef(m.message_id.to_string())),
            ),
            None => (String::new(), false, None),
        };
        return Some(InboundEvent {
            cursor: u.update_id,
            sender: SenderIdentity {
                chat_id,
                user_id: q.from.id.to_string(),
                private_chat,
            },
            kind: InboundKind::Button {
                event_id: q.id,
                data: q.data.unwrap_or_default(),
                message,
            },
        });
    }
    // Other update types produce no event; `PollBatch::next_cursor` still
    // moves past them.
    None
}

/// Map a failed call to a [`ChannelError`]. `description` is already scrubbed.
pub fn classify(code: u16, description: Option<String>, retry_after: Option<u64>) -> ChannelError {
    let desc = description.unwrap_or_else(|| format!("HTTP {code}"));
    match code {
        429 => ChannelError::RateLimited(retry_after.unwrap_or(5)),
        401 | 404 => ChannelError::Unauthorized,
        409 => ChannelError::Conflict(desc),
        500..=599 => ChannelError::Transient(desc),
        _ => ChannelError::Rejected(desc),
    }
}
