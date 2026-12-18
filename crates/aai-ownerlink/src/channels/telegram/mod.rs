//! Telegram as an owner channel, over the official Bot API
//! (<https://core.telegram.org/bots/api>).
//!
//! * Requests: `POST https://api.telegram.org/bot<token>/<method>` with a JSON
//!   body (<https://core.telegram.org/bots/api#making-requests>). The token is
//!   part of the URL, so every error is built WITHOUT the URL
//!   (`reqwest::Error::without_url`) and scrubbed of the token, and redirects
//!   are refused.
//! * Inbound: `getUpdates` long polling with `offset`, `timeout` and
//!   `allowed_updates` (<https://core.telegram.org/bots/api#getupdates>).
//! * Outbound: `sendMessage` with NO `parse_mode`, link previews off and an
//!   inline keyboard (<https://core.telegram.org/bots/api#sendmessage>,
//!   <https://core.telegram.org/bots/api#inlinekeyboardmarkup>;
//!   `callback_data` is 1-64 bytes,
//!   <https://core.telegram.org/bots/api#inlinekeyboardbutton>).
//! * Button presses: `answerCallbackQuery`
//!   (<https://core.telegram.org/bots/api#answercallbackquery>).
//! * Setup check: `getMe` (<https://core.telegram.org/bots/api#getme>).

mod wire;

use crate::channel::{
    ChannelFactory, MessageRef, OutboundMessage, OwnerChannel, PeerAddress, PollBatch,
};
use crate::error::ChannelError;
use crate::model::ChannelKind;
use async_trait::async_trait;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use wire::{Envelope, SentMessage, Update, User, classify, to_event};

pub const DEFAULT_API_BASE: &str = "https://api.telegram.org";
const MAX_RESPONSE_BYTES: usize = 1 << 20;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_UPDATES: u32 = 50;

/// Builds [`TelegramChannel`]s. `api_base` is the Bot API server (the
/// official one by default; tests use a loopback stand-in).
pub struct TelegramFactory {
    api_base: String,
    client: reqwest::Client,
}

impl TelegramFactory {
    pub fn new() -> Result<Self, ChannelError> {
        Self::with_base(DEFAULT_API_BASE)
    }

    pub fn with_base(api_base: impl Into<String>) -> Result<Self, ChannelError> {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| ChannelError::Transient(format!("http client: {}", e.without_url())))?;
        Ok(Self {
            api_base: api_base.into().trim_end_matches('/').to_string(),
            client,
        })
    }
}

/// BotFather tokens look like `123456789:AA...` (digits, colon, 30+ url-safe chars).
pub fn looks_like_bot_token(s: &str) -> bool {
    let Some((id, secret)) = s.split_once(':') else {
        return false;
    };
    (3..=20).contains(&id.len())
        && id.bytes().all(|b| b.is_ascii_digit())
        && (30..=100).contains(&secret.len())
        && secret
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

impl ChannelFactory for TelegramFactory {
    fn kind(&self) -> ChannelKind {
        ChannelKind::Telegram
    }

    fn connect(&self, secret: &str) -> Result<Arc<dyn OwnerChannel>, ChannelError> {
        if !looks_like_bot_token(secret) {
            return Err(ChannelError::Rejected(
                "that is not a bot token in the form BotFather gives".into(),
            ));
        }
        Ok(Arc::new(TelegramChannel {
            api_base: self.api_base.clone(),
            token: secret.to_string(),
            client: self.client.clone(),
        }))
    }
}

/// A connected bot. Deliberately not `Debug`: it holds the token.
pub struct TelegramChannel {
    api_base: String,
    token: String,
    client: reqwest::Client,
}

impl TelegramChannel {
    /// Remove the token from any text that might leave this module.
    fn scrub(&self, s: &str) -> String {
        let mut out = s.replace(&self.token, "<redacted>");
        if let Some((_, secret)) = self.token.split_once(':') {
            out = out.replace(secret, "<redacted>");
        }
        out.chars().take(200).collect()
    }

    async fn call<T: DeserializeOwned>(
        &self,
        method: &str,
        body: &Value,
        timeout: Duration,
    ) -> Result<T, ChannelError> {
        let url = format!("{}/bot{}/{}", self.api_base, self.token, method);
        let resp = self
            .client
            .post(url)
            .json(body)
            .timeout(timeout)
            .send()
            .await
            .map_err(|e| ChannelError::Transient(self.scrub(&e.without_url().to_string())))?;
        let status = resp.status().as_u16();
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| ChannelError::Transient(self.scrub(&e.without_url().to_string())))?;
        if bytes.len() > MAX_RESPONSE_BYTES {
            return Err(ChannelError::Transient("response too large".into()));
        }
        let Ok(env) = serde_json::from_slice::<Envelope<T>>(&bytes) else {
            return Err(classify(
                status,
                Some(format!("unexpected response (HTTP {status})")),
                None,
            ));
        };
        if env.ok {
            return env
                .result
                .ok_or_else(|| ChannelError::Transient("response without a result".into()));
        }
        let code = env.error_code.unwrap_or(status);
        let desc = env.description.map(|d| self.scrub(&d));
        Err(classify(
            code,
            desc,
            env.parameters.and_then(|p| p.retry_after),
        ))
    }
}

#[async_trait]
impl OwnerChannel for TelegramChannel {
    async fn verify(&self) -> Result<(), ChannelError> {
        let me: User = self.call("getMe", &json!({}), REQUEST_TIMEOUT).await?;
        if !me.is_bot {
            return Err(ChannelError::Rejected(
                "the token does not belong to a bot".into(),
            ));
        }
        Ok(())
    }

    async fn poll(
        &self,
        cursor: Option<i64>,
        timeout_secs: u64,
    ) -> Result<PollBatch, ChannelError> {
        let mut body = json!({
            "timeout": timeout_secs,
            "limit": MAX_UPDATES,
            "allowed_updates": ["message", "callback_query"],
        });
        if let Some(offset) = cursor {
            body["offset"] = json!(offset);
        }
        let wait = Duration::from_secs(timeout_secs) + REQUEST_TIMEOUT;
        let updates: Vec<Update> = self.call("getUpdates", &body, wait).await?;
        let next_cursor = updates.iter().map(|u| u.update_id + 1).max();
        let mut events: Vec<_> = updates.into_iter().filter_map(to_event).collect();
        events.sort_by_key(|e| e.cursor);
        Ok(PollBatch {
            events,
            next_cursor,
        })
    }

    async fn send(
        &self,
        to: &PeerAddress,
        msg: &OutboundMessage,
    ) -> Result<MessageRef, ChannelError> {
        let chat_id: Value = match to.chat_id.parse::<i64>() {
            Ok(n) => json!(n),
            Err(_) => json!(to.chat_id),
        };
        // No "parse_mode": the text is shown literally, so untrusted content
        // cannot add formatting or disguised links.
        let mut body = json!({
            "chat_id": chat_id,
            "text": msg.text,
            "link_preview_options": { "is_disabled": true },
        });
        if !msg.buttons.is_empty() {
            let row: Vec<Value> = msg
                .buttons
                .iter()
                .map(|b| json!({ "text": b.label, "callback_data": b.data }))
                .collect();
            body["reply_markup"] = json!({ "inline_keyboard": [row] });
        }
        let sent: SentMessage = self.call("sendMessage", &body, REQUEST_TIMEOUT).await?;
        Ok(MessageRef(sent.message_id.to_string()))
    }

    async fn answer_button(&self, event_id: &str, text: &str) -> Result<(), ChannelError> {
        let text: String = text.chars().take(200).collect();
        let _: bool = self
            .call(
                "answerCallbackQuery",
                &json!({ "callback_query_id": event_id, "text": text }),
                REQUEST_TIMEOUT,
            )
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::looks_like_bot_token;

    #[test]
    fn token_shape() {
        assert!(looks_like_bot_token(
            "123456789:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw"
        ));
        assert!(!looks_like_bot_token("not a token"));
        assert!(!looks_like_bot_token("12:short"));
    }
}
