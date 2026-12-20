//! Discord's channel webhooks, send only.
//!
//! * Address: `https://discord.com/api/webhooks/{id}/{token}`. Only the id and
//!   the token are taken from what the owner pasted; every request goes to
//!   [`API_BASE`], whatever Discord address was pasted.
//! * Sending: `POST /webhooks/{id}/{token}?wait=true`, at most 2000 characters
//!   of `content`; `allowed_mentions: {"parse": []}` suppresses every mention;
//!   flag `1 << 2` suppresses link previews
//!   (<https://docs.discord.com/developers/resources/webhook#execute-webhook>,
//!   <https://docs.discord.com/developers/resources/message>).
//! * Limits: read from the answer, never assumed: `Retry-After` /
//!   `retry_after` on 429, `X-RateLimit-Remaining` and `-Reset-After`
//!   otherwise; an address that answers 404 is not used again
//!   (<https://docs.discord.com/developers/topics/rate-limits>).
//!
//! The token is part of the URL, so no error carries a URL and
//! [`WebhookAddress`] has no `Debug`.

use aai_core::{CoreError, CoreResult};
use reqwest::header::HeaderMap;
use serde_json::{Value, json};
use std::time::Duration;

const API_BASE: &str = "https://discord.com";
/// Discord's own hosts: the current one, its test clients, and the old name.
const HOSTS: [&str; 4] = [
    "discord.com",
    "ptb.discord.com",
    "canary.discord.com",
    "discordapp.com",
];
const API_VERSION: &str = "v10";
/// Discord asks for this form of user agent.
const USER_AGENT: &str = concat!(
    "DiscordBot (https://github.com/Dom-in/AmericanAI, ",
    env!("CARGO_PKG_VERSION"),
    ")"
);
const SUPPRESS_EMBEDS: u32 = 1 << 2;
const MAX_RESPONSE_BYTES: usize = 256 * 1024;
/// Wait when Discord limits us without saying how long.
const DEFAULT_RETRY_SECS: i64 = 60;
const MAX_RETRY_SECS: i64 = 86_400;

/// Where to post. Deliberately not `Debug`: it holds the token.
pub struct WebhookAddress {
    id: String,
    token: String,
}

impl WebhookAddress {
    /// Read an address the owner pasted. The error never repeats the input.
    pub fn parse(raw: &str) -> Result<Self, &'static str> {
        const SHAPE: &str =
            "paste the whole webhook address; it starts with https://discord.com/api/webhooks/";
        let url = reqwest::Url::parse(raw.trim()).map_err(|_| SHAPE)?;
        let host = url.host_str().unwrap_or_default();
        if url.scheme() != "https" || !HOSTS.contains(&host) || url.port().is_some() {
            return Err(
                "only webhook addresses of Discord itself (https://discord.com) are accepted",
            );
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(SHAPE);
        }
        if url.query().is_some() || url.fragment().is_some() {
            return Err("paste the address as Discord gives it, without anything after it");
        }
        let mut parts: Vec<&str> = url
            .path_segments()
            .map(Iterator::collect)
            .unwrap_or_default();
        let version = |p: &&str| {
            p.strip_prefix('v').is_some_and(|n| {
                !n.is_empty() && n.len() <= 3 && n.bytes().all(|b| b.is_ascii_digit())
            })
        };
        if parts.len() == 5 && version(&parts[1]) {
            parts.remove(1);
        }
        match parts.as_slice() {
            ["api", "webhooks", id, token] => Self::from_parts(id, token).ok_or(SHAPE),
            _ => Err(SHAPE),
        }
    }

    pub(super) fn from_parts(id: &str, token: &str) -> Option<Self> {
        let id_ok = (15..=20).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit());
        let token_ok = (40..=120).contains(&token.len())
            && token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        (id_ok && token_ok).then(|| Self {
            id: id.to_string(),
            token: token.to_string(),
        })
    }

    /// Discord's public id of the webhook. Not a secret.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// For the credential store only.
    pub(super) fn token(&self) -> &str {
        &self.token
    }
}

/// Discord took the message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sent {
    /// The limit is used up: send nothing for this many seconds.
    pub wait_secs: Option<i64>,
}

/// Why a message was not, or perhaps not, posted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SendError {
    /// Not posted; try again after this many seconds.
    RateLimited(i64),
    /// Discord does not accept this address (any more). Stop using it.
    Refused(u16),
    /// Discord did not accept this message. Sending it again will not help.
    Rejected(u16),
    /// It never reached Discord, or Discord said it is unavailable.
    NotSent(String),
    /// It may have been posted: sending it again could repeat it.
    Unknown(String),
}

impl std::fmt::Display for SendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::RateLimited(s) => write!(f, "Discord asked to wait {s} seconds"),
            Self::Refused(401 | 404) => f.write_str(
                "Discord does not know this webhook any more; make a new one in the channel's settings and paste its address",
            ),
            Self::Refused(code) => write!(f, "Discord refused the webhook (HTTP {code})"),
            Self::Rejected(code) => write!(f, "Discord did not accept the message (HTTP {code})"),
            Self::NotSent(m) => write!(f, "Discord could not be reached: {m}"),
            Self::Unknown(m) => write!(f, "Discord did not confirm the message: {m}"),
        }
    }
}

impl From<SendError> for CoreError {
    fn from(e: SendError) -> Self {
        match e {
            SendError::Refused(_) => Self::Invalid(e.to_string()),
            _ => Self::Provider(e.to_string()),
        }
    }
}

#[derive(Clone)]
pub struct DiscordClient {
    http: reqwest::Client,
    base: String,
}

impl DiscordClient {
    pub fn official() -> CoreResult<Self> {
        Self::build(API_BASE.to_string())
    }

    /// A stand-in on this computer, for tests. Any other address is refused.
    pub fn stand_in(addr: std::net::SocketAddr) -> CoreResult<Self> {
        if !addr.ip().is_loopback() {
            return Err(CoreError::Invalid(
                "a stand-in must be on this computer".into(),
            ));
        }
        Self::build(format!("http://{addr}"))
    }

    fn build(base: String) -> CoreResult<Self> {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(20))
            // The token is in the URL: never follow it anywhere else.
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .user_agent(USER_AGENT)
            .build()
            .map_err(|e| CoreError::Internal(format!("HTTP client: {}", e.without_url())))?;
        Ok(Self { http, base })
    }

    fn url(&self, a: &WebhookAddress) -> String {
        format!(
            "{}/api/{API_VERSION}/webhooks/{}/{}",
            self.base, a.id, a.token
        )
    }

    /// Ask Discord whether the address is a channel webhook. Posts nothing.
    pub async fn verify(&self, a: &WebhookAddress) -> Result<(), SendError> {
        let resp = self.http.get(self.url(a)).send().await.map_err(network)?;
        let (status, _, body) = read(resp).await?;
        match status {
            // 1 = "Incoming": made for a channel, posts with its token.
            200 if body["type"].as_u64() == Some(1) && body["id"].as_str() == Some(&a.id) => Ok(()),
            200 => Err(SendError::Rejected(status)),
            _ => Err(failed(status, None, &body)),
        }
    }

    /// Post one message and wait for Discord's confirmation.
    pub async fn send(&self, a: &WebhookAddress, text: &str) -> Result<Sent, SendError> {
        let body = json!({
            "content": text,
            "allowed_mentions": { "parse": [] },
            "flags": SUPPRESS_EMBEDS,
        });
        let resp = self
            .http
            .post(self.url(a))
            .query(&[("wait", "true")])
            .json(&body)
            .send()
            .await
            .map_err(network)?;
        let status = resp.status().as_u16();
        if (200..300).contains(&status) {
            return Ok(Sent {
                wait_secs: exhausted(resp.headers()),
            });
        }
        let (status, headers, body) = read(resp).await?;
        Err(failed(status, Some(&headers), &body))
    }
}

fn network(e: reqwest::Error) -> SendError {
    // Without the URL: it holds the token.
    let e = e.without_url();
    if e.is_connect() || e.is_builder() {
        SendError::NotSent("no connection".into())
    } else if e.is_timeout() {
        SendError::Unknown("no answer in time".into())
    } else {
        SendError::Unknown("the connection broke".into())
    }
}

/// Status, headers and the JSON body (`Null` when it is none, or too long).
async fn read(mut resp: reqwest::Response) -> Result<(u16, HeaderMap, Value), SendError> {
    let status = resp.status().as_u16();
    let headers = resp.headers().clone();
    let mut bytes = Vec::new();
    // The status decides; a body that breaks off only loses the details.
    while let Ok(Some(chunk)) = resp.chunk().await {
        if bytes.len() + chunk.len() > MAX_RESPONSE_BYTES {
            return Ok((status, headers, Value::Null));
        }
        bytes.extend_from_slice(&chunk);
    }
    let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    Ok((status, headers, body))
}

fn seconds(headers: &HeaderMap, name: &str) -> Option<f64> {
    headers.get(name)?.to_str().ok()?.trim().parse().ok()
}

/// Whole seconds, rounded up, at least one and at most a day.
fn wait(secs: f64) -> Option<i64> {
    (secs.is_finite() && secs >= 0.0)
        .then(|| (secs.ceil().min(MAX_RETRY_SECS as f64) as i64).max(1))
}

fn exhausted(h: &HeaderMap) -> Option<i64> {
    (seconds(h, "x-ratelimit-remaining")? < 1.0)
        .then(|| seconds(h, "x-ratelimit-reset-after").and_then(wait))
        .flatten()
}

fn failed(status: u16, headers: Option<&HeaderMap>, body: &Value) -> SendError {
    match status {
        429 => {
            // Both say the same; the longer one is the safe one.
            let from_header = headers
                .and_then(|h| seconds(h, "retry-after"))
                .and_then(wait);
            let from_body = body["retry_after"].as_f64().and_then(wait);
            SendError::RateLimited(from_header.max(from_body).unwrap_or(DEFAULT_RETRY_SECS))
        }
        401 | 403 | 404 => SendError::Refused(status),
        503 => SendError::NotSent("Discord is unavailable (HTTP 503)".into()),
        400..=499 => SendError::Rejected(status),
        _ => SendError::Unknown(format!("HTTP {status}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "123456789012345678";

    fn token() -> String {
        "aB3_-".repeat(13)
    }

    #[test]
    fn only_discords_own_addresses_are_taken() {
        let t = token();
        for ok in [
            format!("https://discord.com/api/webhooks/{ID}/{t}"),
            format!("  https://discord.com/api/v10/webhooks/{ID}/{t}\n"),
            format!("https://ptb.discord.com/api/webhooks/{ID}/{t}"),
            format!("https://canary.discord.com/api/webhooks/{ID}/{t}"),
            format!("https://discordapp.com/api/webhooks/{ID}/{t}"),
            format!("https://DISCORD.com/api/webhooks/{ID}/{t}"),
        ] {
            let a = WebhookAddress::parse(&ok).unwrap_or_else(|e| panic!("{ok}: {e}"));
            assert_eq!((a.id(), a.token()), (ID, t.as_str()));
        }
        for bad in [
            format!("http://discord.com/api/webhooks/{ID}/{t}"),
            format!("https://discord.com.evil.example/api/webhooks/{ID}/{t}"),
            format!("https://evil.example/api/webhooks/{ID}/{t}"),
            format!("https://discord.com@evil.example/api/webhooks/{ID}/{t}"),
            format!("https://user@discord.com/api/webhooks/{ID}/{t}"),
            format!("https://discord.com:8443/api/webhooks/{ID}/{t}"),
            format!("https://xdiscord.com/api/webhooks/{ID}/{t}"),
            format!("https://discord.com/api/webhooks/{ID}/{t}/github"),
            format!("https://discord.com/api/webhooks/{ID}/{t}?wait=false"),
            format!("https://discord.com/api/webhooks/{ID}/short"),
            format!("https://discord.com/api/webhooks/../{ID}/{t}"),
            format!("https://discord.com/api/channels/{ID}/{t}"),
            String::new(),
        ] {
            let e = WebhookAddress::parse(&bad)
                .err()
                .unwrap_or_else(|| panic!("accepted {bad}"));
            assert!(!e.contains(&t), "an error must not repeat the token");
        }
    }

    #[test]
    fn answers_are_told_apart() {
        let mut h = HeaderMap::new();
        h.insert("retry-after", "2".parse().unwrap());
        let body = json!({"retry_after": 64.57, "global": false});
        assert_eq!(failed(429, Some(&h), &body), SendError::RateLimited(65));
        assert_eq!(failed(429, None, &Value::Null), SendError::RateLimited(60));
        assert_eq!(
            failed(429, None, &json!({"retry_after": 1e12})),
            SendError::RateLimited(MAX_RETRY_SECS)
        );
        assert_eq!(failed(404, None, &Value::Null), SendError::Refused(404));
        assert_eq!(failed(400, None, &Value::Null), SendError::Rejected(400));
        assert!(matches!(
            failed(503, None, &Value::Null),
            SendError::NotSent(_)
        ));
        assert!(matches!(
            failed(502, None, &Value::Null),
            SendError::Unknown(_)
        ));

        h.insert("x-ratelimit-remaining", "0".parse().unwrap());
        h.insert("x-ratelimit-reset-after", "1.2".parse().unwrap());
        assert_eq!(exhausted(&h), Some(2));
        h.insert("x-ratelimit-remaining", "3".parse().unwrap());
        assert_eq!(exhausted(&h), None);
    }

    #[test]
    fn a_stand_in_is_only_on_this_computer() {
        assert!(DiscordClient::stand_in(([127, 0, 0, 1], 9).into()).is_ok());
        assert!(DiscordClient::stand_in(([8, 8, 8, 8], 443).into()).is_err());
    }
}
