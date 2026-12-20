//! Requests to addresses an MCP server told us about.
//!
//! A server is untrusted and names the addresses of its sign-in service
//! itself. Without a limit a public server could make the application call
//! devices in the owner's home or office network. So every address must be
//! at least as public as the server's own: one on the internet may only name
//! others on the internet, one on this computer may name any.

use crate::error::{McpError, McpResult};
use futures::StreamExt;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderValue};
use reqwest::{RequestBuilder, Url};
use serde_json::Value;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

const MAX_DOCUMENT: usize = 256 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);

/// How far away an address is. Ordered from the most public.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Place {
    Internet,
    PrivateNetwork,
    ThisComputer,
}

fn place(ip: IpAddr) -> Place {
    let v4 = |ip: Ipv4Addr| {
        let o = ip.octets();
        if ip.is_loopback() || o[0] == 0 {
            Place::ThisComputer
        } else if ip.is_private()
            || ip.is_link_local()
            || ip.is_multicast()
            || o[0] >= 240
            || (o[0] == 100 && (64..128).contains(&o[1]))
            || (o[0] == 198 && (18..20).contains(&o[1]))
            || (o[0] == 192 && o[1] == 0 && o[2] == 0)
        {
            Place::PrivateNetwork
        } else {
            Place::Internet
        }
    };
    match ip {
        IpAddr::V4(ip) => v4(ip),
        IpAddr::V6(ip) => {
            let s = ip.segments();
            if ip.is_loopback() || ip.is_unspecified() {
                Place::ThisComputer
            } else if let Some(inner) = ip.to_ipv4_mapped() {
                v4(inner)
            } else if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
                // NAT64: the IPv4 address is in the last 32 bits.
                let [a, b] = s[6].to_be_bytes();
                let [c, d] = s[7].to_be_bytes();
                v4(Ipv4Addr::new(a, b, c, d))
            } else if (s[0] & 0xfe00) == 0xfc00 || (s[0] & 0xffc0) == 0xfe80 || ip.is_multicast() {
                Place::PrivateNetwork
            } else {
                Place::Internet
            }
        }
    }
}

/// The address written in a URL's host, if it is one.
fn literal_ip(url: &Url) -> Option<IpAddr> {
    url.host_str()?.trim_matches(['[', ']']).parse().ok()
}

fn is_loopback_host(url: &Url) -> bool {
    url.host_str()
        .is_some_and(|h| h.eq_ignore_ascii_case("localhost"))
        || literal_ip(url).is_some_and(|ip| ip.is_loopback())
}

struct Limited(Place);

impl Resolve for Limited {
    fn resolve(&self, name: Name) -> Resolving {
        let limit = self.0;
        Box::pin(async move {
            let found: Vec<SocketAddr> =
                tokio::net::lookup_host((name.as_str(), 0)).await?.collect();
            if found.iter().any(|a| place(a.ip()) > limit) {
                return Err("the name leads into a private network".into());
            }
            Ok(Box::new(found.into_iter()) as Addrs)
        })
    }
}

/// An HTTP client for one server's sign-in service.
pub(super) struct Net {
    client: reqwest::Client,
    limit: Place,
}

impl Net {
    pub async fn for_server(server: &Url, connect_timeout: Duration) -> McpResult<Self> {
        let limit = match (literal_ip(server), server.host_str()) {
            (Some(ip), _) => place(ip),
            (None, Some(host)) => tokio::net::lookup_host((host, 0))
                .await
                .map_err(|e| McpError::Transport(format!("the server's name: {e}")))?
                .map(|a| place(a.ip()))
                .max()
                .unwrap_or(Place::Internet),
            (None, None) => return Err(McpError::Invalid("the server address has no host".into())),
        };
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(connect_timeout)
            .timeout(REQUEST_TIMEOUT)
            .dns_resolver(Arc::new(Limited(limit)))
            .user_agent(concat!("AmericanAI-MCP/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| McpError::Transport(format!("HTTP client: {e}")))?;
        Ok(Self { client, limit })
    }

    /// Check an address the server or its sign-in service gave us.
    pub fn check(&self, what: &str, address: &str) -> McpResult<Url> {
        let refuse = |why: &str| McpError::SignIn(format!("{what} {why}"));
        let url = Url::parse(address).map_err(|_| refuse("is not a valid address"))?;
        let local = self.limit == Place::ThisComputer && is_loopback_host(&url);
        if url.scheme() != "https" && !(url.scheme() == "http" && local) {
            return Err(refuse("is not an https address"));
        }
        if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
            return Err(refuse("carries something it should not"));
        }
        if literal_ip(&url).is_some_and(|ip| place(ip) > self.limit) {
            return Err(refuse("leads into a private network"));
        }
        Ok(url)
    }

    async fn send(&self, request: RequestBuilder) -> McpResult<(u16, Option<Value>)> {
        let failed = |e: reqwest::Error| McpError::Transport(e.without_url().to_string());
        let response = request
            .header(ACCEPT, "application/json")
            .send()
            .await
            .map_err(failed)?;
        let status = response.status().as_u16();
        let mut stream = response.bytes_stream();
        let mut body = Vec::new();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(failed)?;
            if body.len() + chunk.len() > MAX_DOCUMENT {
                return Err(McpError::MessageTooLarge {
                    limit: MAX_DOCUMENT,
                });
            }
            body.extend_from_slice(&chunk);
        }
        Ok((status, serde_json::from_slice(&body).ok()))
    }

    /// A JSON document, or `None` when there is none at this address.
    pub async fn document(&self, url: Url) -> McpResult<Option<Value>> {
        let (status, body) = self.send(self.client.get(url)).await?;
        Ok(body.filter(|b| (200..300).contains(&status) && b.is_object()))
    }

    pub async fn post_json(&self, url: Url, body: &Value) -> McpResult<(u16, Option<Value>)> {
        self.send(self.client.post(url).json(body)).await
    }

    pub async fn post_form(
        &self,
        url: Url,
        form: &[(&str, &str)],
        basic: Option<&str>,
    ) -> McpResult<(u16, Option<Value>)> {
        let body = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(form)
            .finish();
        let mut request = self
            .client
            .post(url)
            .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(body);
        if let Some(basic) = basic {
            let mut value = HeaderValue::from_str(&format!("Basic {basic}"))
                .map_err(|_| McpError::Invalid("client credentials".into()))?;
            value.set_sensitive(true);
            request = request.header(AUTHORIZATION, value);
        }
        self.send(request).await
    }

    /// The first request to the server itself, without credentials, to see
    /// what it asks for.
    pub async fn probe(&self, server: Url, body: &Value) -> McpResult<reqwest::Response> {
        self.client
            .post(server)
            .header(ACCEPT, "application/json, text/event-stream")
            .json(body)
            .send()
            .await
            .map_err(|e| McpError::Transport(e.without_url().to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn net(server: &str) -> Net {
        Net::for_server(&Url::parse(server).unwrap(), Duration::from_secs(1))
            .await
            .unwrap()
    }

    #[test]
    fn addresses_are_placed() {
        for (ip, expected) in [
            ("8.8.8.8", Place::Internet),
            ("2606:4700::1111", Place::Internet),
            ("10.1.2.3", Place::PrivateNetwork),
            ("192.168.1.1", Place::PrivateNetwork),
            ("169.254.169.254", Place::PrivateNetwork),
            ("100.64.0.1", Place::PrivateNetwork),
            ("fd00::1", Place::PrivateNetwork),
            ("fe80::1", Place::PrivateNetwork),
            ("::ffff:192.168.1.1", Place::PrivateNetwork),
            ("64:ff9b::c0a8:101", Place::PrivateNetwork),
            ("127.0.0.1", Place::ThisComputer),
            ("0.0.0.0", Place::ThisComputer),
            ("::1", Place::ThisComputer),
            ("::ffff:127.0.0.1", Place::ThisComputer),
        ] {
            assert_eq!(place(ip.parse().unwrap()), expected, "{ip}");
        }
    }

    #[tokio::test]
    async fn a_public_server_cannot_point_inside() {
        let net = net("https://8.8.8.8/mcp").await;
        assert!(net.check("x", "https://auth.example.com/a").is_ok());
        for bad in [
            "http://auth.example.com/a",
            "https://192.168.1.1/",
            "https://127.0.0.1/",
            "https://[::1]/",
            "http://127.0.0.1:80/",
            "https://u:p@auth.example.com/",
            "https://auth.example.com/#x",
            "file:///c:/x",
            "",
        ] {
            assert!(net.check("x", bad).is_err(), "{bad}");
        }
        // A name that resolves to this computer is refused when it is used.
        let url = net.check("x", "https://localhost:9/").unwrap();
        assert!(net.document(url).await.is_err());
    }

    #[tokio::test]
    async fn a_local_server_may_use_local_addresses() {
        let local = net("http://127.0.0.1:8000/mcp").await;
        assert!(local.check("x", "http://127.0.0.1:9000/").is_ok());
        assert!(local.check("x", "http://localhost:9000/").is_ok());
        assert!(local.check("x", "http://192.168.1.1/").is_err());
        let office = net("https://10.0.0.5/mcp").await;
        assert!(office.check("x", "https://10.0.0.6/").is_ok());
        assert!(office.check("x", "https://127.0.0.1/").is_err());
    }
}
