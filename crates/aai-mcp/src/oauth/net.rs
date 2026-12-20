//! Requests to addresses an MCP server told us about.
//!
//! A server is untrusted and names the addresses of its sign-in service
//! itself, and whoever owns a name also decides what it resolves to. Without
//! a limit a server on the internet could make the application call devices
//! in the owner's home or office, or programs on this computer. So:
//!
//! * addresses on the internet may always be used;
//! * this computer only if the owner typed `localhost` or a loopback address;
//! * a private address only on the server's own host, and only if that host
//!   has no address on the internet;
//! * every lookup is checked and the connection goes to a checked address.
//!   The server's own host is looked up once and keeps its addresses.

use crate::error::{McpError, McpResult};
use futures::future::BoxFuture;
use futures::{FutureExt, StreamExt};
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
    let ip: IpAddr = url.host_str()?.trim_matches(['[', ']']).parse().ok()?;
    Some(ip.to_canonical())
}

fn is_loopback_host(url: &Url) -> bool {
    url.host_str()
        .is_some_and(|h| h.eq_ignore_ascii_case("localhost"))
        || literal_ip(url).is_some_and(|ip| ip.is_loopback())
}

type BoxError = Box<dyn std::error::Error + Send + Sync>;
type Lookup = Arc<dyn Fn(String) -> BoxFuture<'static, std::io::Result<Vec<IpAddr>>> + Send + Sync>;

fn system_lookup() -> Lookup {
    Arc::new(|host| {
        async move {
            let found = tokio::net::lookup_host((host.as_str(), 0)).await?;
            Ok(found.map(|a| a.ip()).collect())
        }
        .boxed()
    })
}

/// Why a name was not connected to. Found again in the request's error by
/// [`failed`], so the owner reads the reason. The name may also be that of
/// the system's proxy, which reqwest looks up the same way.
#[derive(Debug, thiserror::Error)]
#[error(
    "{0} leads into a private network, so it was not used. If {0} is your proxy, set the proxy by its IP address instead"
)]
struct Private(String);

/// What went wrong with a request, without its address.
fn failed(error: reqwest::Error) -> McpError {
    let error = error.without_url();
    let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(&error);
    while let Some(e) = cause {
        if let Some(private) = e.downcast_ref::<Private>() {
            return McpError::Transport(private.to_string());
        }
        cause = e.source();
    }
    McpError::Transport(error.to_string())
}

/// Which addresses a server and its sign-in service may lead to.
enum Reach {
    /// The owner typed this computer's own address: any.
    Any,
    /// The internet, and the server's own host at the addresses it had when
    /// it was looked up.
    Own {
        host: String,
        addresses: Vec<IpAddr>,
    },
}

impl Reach {
    async fn of(server: &Url, lookup: &Lookup) -> McpResult<Self> {
        let host = server
            .host_str()
            .ok_or_else(|| McpError::Invalid("the server address has no host".into()))?;
        if is_loopback_host(server) {
            return Ok(Self::Any);
        }
        let found = match literal_ip(server) {
            Some(ip) => vec![ip],
            None => lookup(host.to_string())
                .await
                .map_err(|e| McpError::Transport(format!("the server's name: {e}")))?,
        };
        // The most public address counts: a server on the internet gains
        // nothing by listing a private address as well.
        let place_of_server = found.iter().map(|ip| place(*ip)).min();
        let addresses = match place_of_server {
            Some(p) if p < Place::ThisComputer => {
                found.into_iter().filter(|ip| place(*ip) == p).collect()
            }
            Some(_) => {
                return Err(McpError::SignIn(
                    "the server's name leads to this computer; use localhost in its address if that is right".into(),
                ));
            }
            None => return Err(McpError::Transport("the server's name: no address".into())),
        };
        Ok(Self::Own {
            host: host.to_string(),
            addresses,
        })
    }

    /// The addresses to connect to for a name, all of them allowed.
    async fn resolve(&self, name: &str, lookup: &Lookup) -> Result<Vec<IpAddr>, BoxError> {
        if let Self::Own { host, addresses } = self
            && host == name
        {
            return Ok(addresses.clone());
        }
        let mut found = lookup(name.to_string()).await?;
        if matches!(self, Self::Own { .. }) {
            found.retain(|ip| place(*ip) == Place::Internet);
            if found.is_empty() {
                return Err(Private(name.to_string()).into());
            }
        }
        Ok(found)
    }

    /// Whether an address written as numbers may be used. These are never
    /// looked up.
    fn allows(&self, ip: IpAddr) -> bool {
        match self {
            Self::Any => true,
            Self::Own { host, addresses } => {
                place(ip) == Place::Internet
                    // The owner typed this address itself.
                    || (addresses == &[ip]
                        && host.trim_matches(['[', ']']).parse::<IpAddr>().is_ok())
            }
        }
    }
}

struct Limited {
    reach: Arc<Reach>,
    lookup: Lookup,
}

impl Resolve for Limited {
    fn resolve(&self, name: Name) -> Resolving {
        let (reach, lookup) = (self.reach.clone(), self.lookup.clone());
        Box::pin(async move {
            let found = reach.resolve(name.as_str(), &lookup).await?;
            Ok(Box::new(found.into_iter().map(|ip| SocketAddr::new(ip, 0))) as Addrs)
        })
    }
}

/// An HTTP client for one server's sign-in service.
pub(super) struct Net {
    client: reqwest::Client,
    reach: Arc<Reach>,
}

impl Net {
    pub async fn for_server(server: &Url, connect_timeout: Duration) -> McpResult<Self> {
        Self::with_lookup(server, connect_timeout, system_lookup()).await
    }

    async fn with_lookup(
        server: &Url,
        connect_timeout: Duration,
        lookup: Lookup,
    ) -> McpResult<Self> {
        let reach = Arc::new(Reach::of(server, &lookup).await?);
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(connect_timeout)
            .timeout(REQUEST_TIMEOUT)
            .dns_resolver(Arc::new(Limited {
                reach: reach.clone(),
                lookup,
            }))
            .user_agent(concat!("AmericanAI-MCP/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| McpError::Transport(format!("HTTP client: {e}")))?;
        Ok(Self { client, reach })
    }

    /// Check an address the server or its sign-in service gave us.
    pub fn check(&self, what: &str, address: &str) -> McpResult<Url> {
        let refuse = |why: &str| McpError::SignIn(format!("{what} {why}"));
        let url = Url::parse(address).map_err(|_| refuse("is not a valid address"))?;
        let local = matches!(*self.reach, Reach::Any) && is_loopback_host(&url);
        if url.scheme() != "https" && !(url.scheme() == "http" && local) {
            return Err(refuse("is not an https address"));
        }
        if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
            return Err(refuse("carries something it should not"));
        }
        if literal_ip(&url).is_some_and(|ip| !self.reach.allows(ip)) {
            return Err(refuse("leads into a private network"));
        }
        Ok(url)
    }

    async fn send(&self, request: RequestBuilder) -> McpResult<(u16, Option<Value>)> {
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
            .map_err(failed)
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
        // In the office: its own host, but no other device there.
        let office = net("https://10.0.0.5/mcp").await;
        assert!(office.check("x", "https://10.0.0.5:8443/").is_ok());
        assert!(office.check("x", "https://10.0.0.6/").is_err());
        assert!(office.check("x", "https://127.0.0.1/").is_err());
    }

    /// Names and the answers they give, one after the other; the last stays.
    fn names(answers: &[(&str, &[&[&str]])]) -> Lookup {
        let answers: Vec<(String, Vec<Vec<IpAddr>>)> = answers
            .iter()
            .map(|(name, all)| {
                let all = all
                    .iter()
                    .map(|one| one.iter().map(|ip| ip.parse().unwrap()).collect())
                    .collect();
                (name.to_string(), all)
            })
            .collect();
        let answers = Arc::new(std::sync::Mutex::new(answers));
        Arc::new(move |host| {
            let mut answers = answers.lock().unwrap();
            let all = &mut answers.iter_mut().find(|(n, _)| *n == host).unwrap().1;
            let now = if all.len() > 1 {
                all.remove(0)
            } else {
                all[0].clone()
            };
            async move { Ok(now) }.boxed()
        })
    }

    async fn reach(server: &str, lookup: &Lookup) -> McpResult<Reach> {
        Reach::of(&Url::parse(server).unwrap(), lookup).await
    }

    fn ips(all: &[&str]) -> Vec<IpAddr> {
        all.iter().map(|ip| ip.parse().unwrap()).collect()
    }

    #[tokio::test]
    async fn a_public_server_gains_nothing_by_also_listing_private_addresses() {
        let lookup = names(&[
            (
                "mcp.example.com",
                &[&["127.0.0.1", "192.168.1.1", "8.8.8.8"]],
            ),
            ("inside.example.com", &[&["192.168.1.1"]]),
            ("here.example.com", &[&["127.0.0.1"]]),
            ("mixed.example.com", &[&["::1", "8.8.4.4", "10.0.0.1"]]),
        ]);
        let r = reach("https://mcp.example.com/mcp", &lookup).await.unwrap();
        // Only the public ones of its own addresses are ever connected to.
        let own = r.resolve("mcp.example.com", &lookup).await.unwrap();
        assert_eq!(own, ips(&["8.8.8.8"]));
        assert!(r.resolve("inside.example.com", &lookup).await.is_err());
        assert!(r.resolve("here.example.com", &lookup).await.is_err());
        let mixed = r.resolve("mixed.example.com", &lookup).await.unwrap();
        assert_eq!(mixed, ips(&["8.8.4.4"]));
        for ip in ["127.0.0.1", "192.168.1.1", "::1"] {
            assert!(!r.allows(ip.parse().unwrap()), "{ip}");
        }
    }

    #[tokio::test]
    async fn a_private_name_unlocks_its_own_host_only() {
        let lookup = names(&[
            ("mcp.office", &[&["10.0.0.5", "127.0.0.1"]]),
            ("printer.office", &[&["10.0.0.9"]]),
            ("same.office", &[&["10.0.0.5"]]),
            ("auth.example.com", &[&["8.8.8.8"]]),
        ]);
        let r = reach("https://mcp.office/mcp", &lookup).await.unwrap();
        let own = r.resolve("mcp.office", &lookup).await.unwrap();
        assert_eq!(own, ips(&["10.0.0.5"]));
        assert!(r.resolve("printer.office", &lookup).await.is_err());
        assert!(r.resolve("same.office", &lookup).await.is_err());
        assert!(r.resolve("auth.example.com", &lookup).await.is_ok());
        for ip in ["10.0.0.5", "10.0.0.9", "127.0.0.1"] {
            assert!(!r.allows(ip.parse().unwrap()), "{ip}");
        }
    }

    #[tokio::test]
    async fn this_computer_must_be_typed_by_the_owner() {
        let lookup = names(&[
            ("sneaky.example.com", &[&["127.0.0.1"]]),
            ("localhost", &[&["127.0.0.1"]]),
        ]);
        for refused in [
            "https://sneaky.example.com/mcp",
            "http://0.0.0.0:8000/mcp",
            "http://[::]:8000/mcp",
        ] {
            assert!(reach(refused, &lookup).await.is_err(), "{refused}");
        }
        for typed in [
            "http://localhost:8000/mcp",
            "http://127.0.0.1:8000/mcp",
            "http://[::1]:8000/mcp",
        ] {
            let r = reach(typed, &lookup).await.unwrap();
            assert!(r.resolve("localhost", &lookup).await.is_ok(), "{typed}");
            assert!(r.allows("127.0.0.1".parse().unwrap()), "{typed}");
        }
    }

    #[tokio::test]
    async fn a_name_that_changes_its_answer_gains_nothing() {
        let lookup = names(&[
            ("mcp.example.com", &[&["8.8.8.8"], &["127.0.0.1"]]),
            ("auth.example.com", &[&["8.8.4.4"], &["192.168.1.1"]]),
            ("mcp.office", &[&["10.0.0.5"], &["10.0.0.9"]]),
        ]);
        let r = reach("https://mcp.example.com/mcp", &lookup).await.unwrap();
        for _ in 0..2 {
            let own = r.resolve("mcp.example.com", &lookup).await.unwrap();
            assert_eq!(own, ips(&["8.8.8.8"]));
        }
        // Another host is checked again at every lookup, and what was checked
        // is what is connected to.
        let first = r.resolve("auth.example.com", &lookup).await.unwrap();
        assert_eq!(first, ips(&["8.8.4.4"]));
        assert!(r.resolve("auth.example.com", &lookup).await.is_err());

        let r = reach("https://mcp.office/mcp", &lookup).await.unwrap();
        let own = r.resolve("mcp.office", &lookup).await.unwrap();
        assert_eq!(own, ips(&["10.0.0.5"]));
    }

    #[tokio::test]
    async fn requests_go_through_the_check() {
        // Something listens here; a request that got through would be seen.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let lookup = names(&[
            ("mcp.example.com", &[&["8.8.8.8", "127.0.0.1"]]),
            ("auth.example.com", &[&["127.0.0.1"]]),
        ]);
        let server = Url::parse("https://mcp.example.com/mcp").unwrap();
        let net = Net::with_lookup(&server, Duration::from_secs(1), lookup)
            .await
            .unwrap();
        let url = format!("https://auth.example.com:{port}/register");
        let url = net.check("x", &url).unwrap();
        let error = net.post_json(url, &serde_json::json!({})).await;
        let error = error.unwrap_err().to_string();
        // The owner reads which name it was, and what to do if it is a proxy.
        assert!(
            error.contains("auth.example.com leads into a private"),
            "{error}"
        );
        assert!(error.contains("proxy"), "{error}");
        let seen = tokio::time::timeout(Duration::from_millis(200), listener.accept()).await;
        assert!(seen.is_err(), "the listener was reached");
    }
}
