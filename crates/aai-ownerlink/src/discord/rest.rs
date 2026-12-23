//! Discord's HTTP API (<https://docs.discord.com/developers/reference>).
//!
//! * `Authorization: Bot <token>`: bot tokens only. The token is in a header
//!   marked sensitive, never in an address; errors are scrubbed of it, and
//!   redirects are refused.
//! * Messages carry `allowed_mentions: {"parse": []}`, so nothing an employee
//!   writes pings anyone, and no link previews are made.
//! * 401 stops the bot: Discord asks to stop after a token becomes invalid,
//!   and blocks an address after 10,000 refused requests in ten minutes
//!   (<https://docs.discord.com/developers/topics/rate-limits>).

use super::store::{Bot, Channel};
use super::ws::Hosts;
use super::{parse_id, wire::User};
use crate::channel::{
    ChannelFactory, MessageRef, OutboundMessage, OwnerChannel, PeerAddress, PollBatch,
};
use crate::error::ChannelError;
use crate::model::ChannelKind;
use async_trait::async_trait;
use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderValue, RETRY_AFTER};
use reqwest::{Method, StatusCode};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

const API_BASE: &str = "https://discord.com/api/v10";
const TIMEOUT: Duration = Duration::from_secs(15);
const MAX_RESPONSE_BYTES: usize = 1 << 20;
/// The form Discord asks for; requests without one may be blocked.
const USER_AGENT: &str = concat!(
    "DiscordBot (https://github.com/Domin-Studio/RivoBot, ",
    env!("CARGO_PKG_VERSION"),
    ")"
);
/// Message flags.
const SUPPRESS_EMBEDS: u64 = 1 << 2;
const SUPPRESS_NOTIFICATIONS: u64 = 1 << 12;
/// A server's ordinary text channel.
const GUILD_TEXT: u64 = 0;
/// When Discord says to wait but not how long.
const DEFAULT_WAIT_SECS: u64 = 5;

/// Builds connections to the official API; tests use a loopback stand-in.
pub struct DiscordFactory {
    api_base: String,
    hosts: Hosts,
    client: reqwest::Client,
    /// HTTP/1.1 and no overall time limit: for the Gateway's WebSocket.
    socket_client: reqwest::Client,
}

impl DiscordFactory {
    pub fn new() -> Result<Self, ChannelError> {
        Self::build(API_BASE.into(), Hosts::Official)
    }

    /// A stand-in on this PC. No other address can be given, so the token
    /// cannot be pointed elsewhere.
    pub fn loopback(port: u16) -> Result<Self, ChannelError> {
        Self::build(format!("http://127.0.0.1:{port}/api/v10"), Hosts::Loopback)
    }

    fn build(api_base: String, hosts: Hosts) -> Result<Self, ChannelError> {
        let builder = || {
            reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(10))
                .redirect(reqwest::redirect::Policy::none())
                .https_only(hosts == Hosts::Official)
                .user_agent(USER_AGENT)
        };
        let failed = |e: reqwest::Error| {
            ChannelError::Transient(format!("http client: {}", e.without_url()))
        };
        Ok(Self {
            client: builder().timeout(TIMEOUT).build().map_err(failed)?,
            socket_client: builder().http1_only().build().map_err(failed)?,
            api_base,
            hosts,
        })
    }

    pub(crate) fn rest(&self, token: &str) -> Result<Arc<DiscordRest>, ChannelError> {
        let refused = || {
            ChannelError::Rejected(
                "that is not a bot token as shown on the Bot page of the developer portal".into(),
            )
        };
        if !looks_like_discord_token(token) {
            return Err(refused());
        }
        let mut auth = HeaderValue::from_str(&format!("Bot {token}")).map_err(|_| refused())?;
        auth.set_sensitive(true);
        Ok(Arc::new(DiscordRest {
            api_base: self.api_base.clone(),
            hosts: self.hosts,
            token: token.to_string(),
            auth,
            client: self.client.clone(),
            socket_client: self.socket_client.clone(),
        }))
    }
}

impl ChannelFactory for DiscordFactory {
    fn kind(&self) -> ChannelKind {
        ChannelKind::Discord
    }
    fn connect(&self, secret: &str) -> Result<Arc<dyn OwnerChannel>, ChannelError> {
        Ok(self.rest(secret)?)
    }
}

/// Three dot-separated url-safe parts, as in Discord's reference.
pub fn looks_like_discord_token(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    parts.len() == 3
        && (50..=120).contains(&s.len())
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        })
}

/// A bot's connection to the API. Not `Debug`: it holds the token.
pub struct DiscordRest {
    api_base: String,
    pub(crate) hosts: Hosts,
    pub(crate) token: String,
    auth: HeaderValue,
    client: reqwest::Client,
    pub(crate) socket_client: reqwest::Client,
}

#[derive(Deserialize)]
struct ApiError {
    #[serde(default)]
    message: String,
    #[serde(default)]
    retry_after: Option<f64>,
}

#[derive(Deserialize)]
struct Application {
    id: String,
    /// Missing counts as public: the owner is told, not reassured.
    #[serde(default = "yes")]
    bot_public: bool,
}

fn yes() -> bool {
    true
}

#[derive(Deserialize)]
struct RawChannel {
    id: String,
    #[serde(rename = "type")]
    kind: u64,
    #[serde(default)]
    guild_id: Option<String>,
    #[serde(default)]
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Gateway {
    pub url: String,
    pub session_start_limit: StartLimit,
}

#[derive(Debug, Deserialize)]
pub(crate) struct StartLimit {
    pub remaining: u64,
    /// Milliseconds.
    pub reset_after: u64,
}

#[derive(Deserialize)]
struct Sent {
    id: String,
}

fn wait_secs(headers: &HeaderMap, body: Option<f64>) -> u64 {
    let header = headers
        .get(RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<f64>().ok());
    match body.or(header) {
        Some(s) if s.is_finite() && s >= 0.0 => s.ceil().min(3600.0) as u64,
        _ => DEFAULT_WAIT_SECS,
    }
}

impl DiscordRest {
    /// Remove the token from any text that might leave this module.
    pub(crate) fn scrub(&self, s: &str) -> String {
        s.replace(&self.token, "<redacted>")
            .chars()
            .take(200)
            .collect()
    }

    async fn call<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<T, ChannelError> {
        let failed =
            |e: reqwest::Error| ChannelError::Transient(self.scrub(&e.without_url().to_string()));
        let mut req = self
            .client
            .request(method, format!("{}{path}", self.api_base))
            .header(AUTHORIZATION, self.auth.clone());
        if let Some(b) = body {
            req = req.json(b);
        }
        let mut resp = req.send().await.map_err(failed)?;
        let status = resp.status();
        let headers = resp.headers().clone();
        let mut bytes = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(failed)? {
            if bytes.len() + chunk.len() > MAX_RESPONSE_BYTES {
                return Err(ChannelError::Transient("response too large".into()));
            }
            bytes.extend_from_slice(&chunk);
        }
        if status.is_success() {
            return serde_json::from_slice(&bytes)
                .map_err(|_| ChannelError::Transient("unexpected response".into()));
        }
        let error: Option<ApiError> = serde_json::from_slice(&bytes).ok();
        Err(match status {
            StatusCode::UNAUTHORIZED => ChannelError::Unauthorized,
            StatusCode::TOO_MANY_REQUESTS => ChannelError::RateLimited(
                wait_secs(&headers, error.and_then(|e| e.retry_after)).max(1),
            ),
            s if s.is_server_error() => ChannelError::Transient(format!("HTTP {}", s.as_u16())),
            s => ChannelError::Rejected(match error {
                Some(e) if !e.message.is_empty() => {
                    format!("{} (HTTP {})", self.scrub(&e.message), s.as_u16())
                }
                _ => format!("HTTP {}", s.as_u16()),
            }),
        })
    }

    async fn me(&self) -> Result<User, ChannelError> {
        let me: User = self.call(Method::GET, "/users/@me", None).await?;
        if !me.bot || parse_id(&me.id).is_none() {
            return Err(ChannelError::Rejected(
                "the token does not belong to a bot".into(),
            ));
        }
        Ok(me)
    }

    pub(crate) async fn bot(&self) -> Result<Bot, ChannelError> {
        let me = self.me().await?;
        let app: Application = self.call(Method::GET, "/applications/@me", None).await?;
        if parse_id(&app.id).is_none() {
            return Err(ChannelError::Transient("unexpected response".into()));
        }
        Ok(Bot {
            application_id: app.id,
            bot_user_id: me.id,
            name: crate::text::clean(&me.username, 80),
            is_public: app.bot_public,
        })
    }

    /// A server's text channel the bot can see.
    pub(crate) async fn text_channel(&self, id: i64) -> Result<Channel, ChannelError> {
        let c: RawChannel = self
            .call(Method::GET, &format!("/channels/{id}"), None)
            .await?;
        let guild = c.guild_id.filter(|g| parse_id(g).is_some());
        match guild {
            Some(guild_id) if c.kind == GUILD_TEXT && c.id == id.to_string() => Ok(Channel {
                channel_id: c.id,
                guild_id,
                name: crate::text::clean(&c.name.unwrap_or_default(), 100),
                details: false,
            }),
            _ => Err(ChannelError::Rejected(
                "that is not a text channel of a server".into(),
            )),
        }
    }

    pub(crate) async fn gateway(&self) -> Result<Gateway, ChannelError> {
        self.call(Method::GET, "/gateway/bot", None).await
    }

    /// `nonce` makes a repeated send of the same message appear once.
    pub(crate) async fn post(
        &self,
        channel_id: &str,
        text: &str,
        nonce: &str,
        silent: bool,
    ) -> Result<MessageRef, ChannelError> {
        let id = parse_id(channel_id)
            .ok_or_else(|| ChannelError::Rejected("not a channel id".into()))?;
        let silence = if silent { SUPPRESS_NOTIFICATIONS } else { 0 };
        let body = json!({
            "content": text,
            "nonce": nonce,
            "enforce_nonce": true,
            "allowed_mentions": { "parse": [] },
            "flags": SUPPRESS_EMBEDS | silence,
        });
        let path = format!("/channels/{id}/messages");
        let sent: Sent = self.call(Method::POST, &path, Some(&body)).await?;
        Ok(MessageRef(sent.id))
    }
}

/// So the shared set-up can check the token. Messages come over the Gateway,
/// and there are no buttons.
#[async_trait]
impl OwnerChannel for DiscordRest {
    async fn verify(&self) -> Result<(), ChannelError> {
        self.me().await.map(|_| ())
    }
    async fn poll(&self, _: Option<i64>, _: u64) -> Result<PollBatch, ChannelError> {
        Err(ChannelError::Rejected("Discord is not polled".into()))
    }
    async fn send(
        &self,
        to: &PeerAddress,
        msg: &OutboundMessage,
    ) -> Result<MessageRef, ChannelError> {
        let nonce = crate::crypto::random_token()
            .map_err(|_| ChannelError::Transient("the random source failed".into()))?;
        self.post(&to.chat_id, &msg.text, &nonce, false).await
    }
    async fn answer_button(&self, _: &str, _: &str) -> Result<(), ChannelError> {
        Err(ChannelError::Rejected("Discord has no buttons here".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_shape() {
        let fake = format!("{}.{}.{}", "M".repeat(26), "Fake-x", "f_".repeat(19));
        assert!(looks_like_discord_token(&fake));
        let undotted = fake.replace('.', "");
        for bad in [
            "",
            "a.b.c",
            &undotted,
            &format!("{fake} "),
            &format!("Bot {fake}"),
        ] {
            assert!(!looks_like_discord_token(bad), "{bad}");
        }
    }

    #[test]
    fn waits_are_rounded_up_and_bounded() {
        let h = HeaderMap::new();
        assert_eq!(wait_secs(&h, Some(0.3)), 1);
        assert_eq!(wait_secs(&h, Some(64.57)), 65);
        assert_eq!(wait_secs(&h, Some(1e12)), 3600);
        assert_eq!(wait_secs(&h, Some(f64::NAN)), DEFAULT_WAIT_SECS);
        assert_eq!(wait_secs(&h, None), DEFAULT_WAIT_SECS);
    }
}
