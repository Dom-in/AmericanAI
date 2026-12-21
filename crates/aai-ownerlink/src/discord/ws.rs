//! The outgoing WebSocket to Discord's Gateway.
//!
//! The app's own HTTP client makes the connection and the HTTP/1.1 upgrade,
//! with the same certificate checks as every other request; `tungstenite`
//! reads and writes the frames. The address comes from Discord's answers, so
//! its host is checked before anything is sent to it: the first message
//! after the upgrade carries the bot token.

use super::rest::DiscordRest;
use crate::error::ChannelError;
use reqwest::header::{CONNECTION, UPGRADE};
use reqwest::{StatusCode, Url};
use sha1::{Digest, Sha1};
use std::time::Duration;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};

/// RFC 6455, section 1.3.
const ACCEPT_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_MESSAGE_BYTES: usize = 4 << 20;

pub(crate) type Socket = WebSocketStream<reqwest::Upgraded>;

/// Where the Gateway may be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hosts {
    /// `wss` on `discord.gg` and its subdomains, the host in Discord's docs.
    Official,
    /// The tests' stand-in on this PC.
    Loopback,
}

impl Hosts {
    /// The address to request, with the API version and encoding; `None`
    /// when the token must not go there.
    pub(crate) fn gateway_address(self, raw: &str) -> Option<Url> {
        let url = Url::parse(raw).ok()?;
        if !url.username().is_empty() || url.password().is_some() {
            return None;
        }
        let host = url.host_str()?;
        let base = match self {
            Self::Official => {
                let ours = host == "discord.gg" || host.ends_with(".discord.gg");
                if !ours || url.scheme() != "wss" || url.port().is_some() {
                    return None;
                }
                format!("https://{host}")
            }
            Self::Loopback => {
                if host != "127.0.0.1" || url.scheme() != "ws" {
                    return None;
                }
                format!("http://{host}:{}", url.port()?)
            }
        };
        Url::parse(&format!("{base}/?v=10&encoding=json")).ok()
    }
}

fn accept_key(key: &str) -> String {
    let mut h = Sha1::new();
    h.update(key.as_bytes());
    h.update(ACCEPT_GUID.as_bytes());
    data_encoding::BASE64.encode(h.finalize().as_slice())
}

pub(crate) async fn connect(rest: &DiscordRest, address: &str) -> Result<Socket, ChannelError> {
    let url = rest.hosts.gateway_address(address).ok_or_else(|| {
        ChannelError::Transient("the Gateway address is not one of Discord's".into())
    })?;
    tokio::time::timeout(CONNECT_TIMEOUT, upgrade(rest, url))
        .await
        .map_err(|_| ChannelError::Transient("the Gateway did not answer in time".into()))?
}

async fn upgrade(rest: &DiscordRest, url: Url) -> Result<Socket, ChannelError> {
    let failed =
        |e: reqwest::Error| ChannelError::Transient(rest.scrub(&e.without_url().to_string()));
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce)
        .map_err(|_| ChannelError::Transient("the random source failed".into()))?;
    let key = data_encoding::BASE64.encode(&nonce);
    let resp = rest
        .socket_client
        .get(url)
        .header(CONNECTION, "Upgrade")
        .header(UPGRADE, "websocket")
        .header("Sec-WebSocket-Version", "13")
        .header("Sec-WebSocket-Key", &key)
        .send()
        .await
        .map_err(failed)?;
    let header = |name: &str| {
        resp.headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
    };
    if resp.status() != StatusCode::SWITCHING_PROTOCOLS
        || !header("upgrade").eq_ignore_ascii_case("websocket")
        || header("sec-websocket-accept") != accept_key(&key)
    {
        return Err(ChannelError::Transient(format!(
            "the Gateway did not open a WebSocket (HTTP {})",
            resp.status().as_u16()
        )));
    }
    let stream = resp.upgrade().await.map_err(failed)?;
    let config = WebSocketConfig::default()
        .max_message_size(Some(MAX_MESSAGE_BYTES))
        .max_frame_size(Some(MAX_MESSAGE_BYTES));
    Ok(WebSocketStream::from_raw_socket(stream, Role::Client, Some(config)).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_example_of_the_rfc() {
        assert_eq!(
            accept_key("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }

    #[test]
    fn the_token_goes_only_to_discord() {
        let ok = |u| Hosts::Official.gateway_address(u).map(|u| u.to_string());
        let want = Some("https://gateway.discord.gg/?v=10&encoding=json".to_string());
        assert_eq!(ok("wss://gateway.discord.gg"), want);
        assert_eq!(ok("wss://gateway.discord.gg/?v=6&x=1"), want);
        assert!(ok("wss://gateway-us-east1-b.discord.gg").is_some());
        for bad in [
            "ws://gateway.discord.gg",
            "https://gateway.discord.gg",
            "wss://gateway.discord.gg.evil.example",
            "wss://evildiscord.gg",
            "wss://gateway.discord.gg@evil.example",
            "wss://u:p@gateway.discord.gg",
            "wss://gateway.discord.gg:8443",
            "ws://127.0.0.1:9000",
            "",
        ] {
            assert_eq!(ok(bad), None, "{bad}");
        }
        let local = |u| Hosts::Loopback.gateway_address(u);
        assert!(local("ws://127.0.0.1:9000").is_some());
        assert!(local("ws://192.168.0.2:9000").is_none());
    }
}
