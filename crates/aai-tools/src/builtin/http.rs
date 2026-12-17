//! `http.fetch`: read a web page or API response.
//!
//! id `http.fetch`, permission `http.fetch`, risk Low, effect Read. GET only,
//! `http`/`https` only, capped size and time, and the result is always marked
//! untrusted.
//!
//! SSRF defence: the host is resolved here, every resolved address must be
//! public (unless the caller holds `http.local`), and the connection is then
//! pinned to exactly the vetted addresses, so a second DNS answer cannot
//! redirect it (DNS rebinding). Redirects are followed manually and each hop
//! is vetted the same way. System proxies are bypassed, since a proxy would
//! resolve names itself and void the checks.

use super::{describe, opt_u64, str_arg};
use crate::context::ToolContext;
use crate::descriptor::{Effect, ExecEnvironment, ToolDescriptor, perm};
use crate::error::ToolError;
use crate::output::ToolOutput;
use crate::tool::{CallAssessment, Tool};
use aai_core::RiskLevel;
use async_trait::async_trait;
use reqwest::Url;
use serde_json::{Value, json};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::{Duration, Instant};

const DEFAULT_MAX_BYTES: u64 = 100 * 1024;
const MAX_MAX_BYTES: u64 = 1024 * 1024;
const DEFAULT_TIMEOUT_SECS: u64 = 20;
const MAX_TIMEOUT_SECS: u64 = 60;
const MAX_REDIRECTS: usize = 5;

pub struct HttpFetch {
    descriptor: ToolDescriptor,
}

impl HttpFetch {
    pub fn new() -> Self {
        let mut descriptor = describe(
            "http.fetch",
            "Fetch URL",
            "Fetch a public web page or API endpoint with an HTTP GET request. Only http and https URLs; \
             private, loopback and link-local addresses are blocked. The response is untrusted external content.",
            json!({
                "type": "object",
                "required": ["url"],
                "additionalProperties": false,
                "properties": {
                    "url": {"type": "string", "minLength": 1, "maxLength": 4096, "description": "Absolute http(s) URL."},
                    "max_bytes": {"type": "integer", "minimum": 1, "maximum": MAX_MAX_BYTES, "description": "Cap on response body bytes (default 102400)."},
                    "timeout_secs": {"type": "integer", "minimum": 1, "maximum": MAX_TIMEOUT_SECS, "description": "Overall time limit (default 20)."}
                }
            }),
            "Status line, content type and the response body as text.",
            perm::HTTP_FETCH,
            ExecEnvironment::Network,
            Duration::from_secs(MAX_TIMEOUT_SECS + 15),
            RiskLevel::Low,
            Effect::Read,
        );
        descriptor.limits.max_output_bytes = MAX_MAX_BYTES as usize + 4096;
        Self { descriptor }
    }
}

impl Default for HttpFetch {
    fn default() -> Self {
        Self::new()
    }
}

/// Whether an address is a normal, globally routable unicast address.
/// Everything else (loopback, RFC 1918, link-local incl. cloud metadata,
/// CGNAT, documentation, multicast, reserved, and IPv6 forms that embed such
/// an IPv4 address) is treated as local.
pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => is_public_v6(v6),
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    let blocked = o[0] == 0                                  // "this network"
        || ip.is_loopback()                                  // 127/8
        || ip.is_private()                                   // 10/8, 172.16/12, 192.168/16
        || ip.is_link_local()                                // 169.254/16 (cloud metadata)
        || (o[0] == 100 && (o[1] & 0xc0) == 64)              // 100.64/10 carrier-grade NAT
        || (o[0] == 192 && o[1] == 0 && o[2] == 0)           // 192.0.0/24 protocol assignments
        || ip.is_documentation()                             // 192.0.2/24, 198.51.100/24, 203.0.113/24
        || (o[0] == 198 && (o[1] & 0xfe) == 18)              // 198.18/15 benchmarking
        || o[0] >= 224; // multicast, reserved, broadcast
    !blocked
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    let s = ip.segments();
    // Forms that carry an IPv4 address are judged by that address.
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_public_v4(v4);
    }
    if s[..6] == [0, 0, 0, 0, 0, 0] {
        // ::, ::1 and deprecated IPv4-compatible ::a.b.c.d
        return false;
    }
    let embedded =
        |hi: u16, lo: u16| Ipv4Addr::new((hi >> 8) as u8, hi as u8, (lo >> 8) as u8, lo as u8);
    if s[0] == 0x64 && s[1] == 0xff9b {
        // NAT64 64:ff9b::/96 (and the local-use 64:ff9b:1::/48)
        return s[2] == 0 && is_public_v4(embedded(s[6], s[7]));
    }
    if s[0] == 0x2002 {
        // 6to4 embeds the IPv4 address in the next 32 bits
        return is_public_v4(embedded(s[1], s[2]));
    }
    let blocked = ip.is_multicast()                 // ff00::/8
        || (s[0] & 0xfe00) == 0xfc00                // fc00::/7 unique local
        || (s[0] & 0xffc0) == 0xfe80                // fe80::/10 link-local
        || (s[0] & 0xffc0) == 0xfec0                // fec0::/10 deprecated site-local
        || (s[0] == 0x2001 && s[1] == 0x0db8)       // documentation
        || (s[0] == 0x2001 && s[1] == 0); // Teredo
    !blocked
}

/// Syntactic URL checks that need no network.
fn parse_url(raw: &str) -> Result<Url, ToolError> {
    let url = Url::parse(raw.trim())
        .map_err(|e| ToolError::InvalidArguments(format!("invalid URL: {e}")))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(ToolError::InvalidArguments(format!(
            "only http and https URLs can be fetched, not {}:",
            url.scheme()
        )));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(ToolError::InvalidArguments(
            "URLs with embedded credentials are not allowed".into(),
        ));
    }
    if url.host_str().is_none_or(str::is_empty) {
        return Err(ToolError::InvalidArguments("the URL has no host".into()));
    }
    Ok(url)
}

/// The host as a literal address, when the URL names one directly.
fn literal_ip(url: &Url) -> Option<IpAddr> {
    // For http(s) the URL parser has already normalised every IPv4 spelling
    // (decimal, hex, short forms) to dotted form; IPv6 hosts are bracketed.
    let host = url.host_str()?;
    host.strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host)
        .parse()
        .ok()
}

/// Resolve the URL's host and enforce the address policy. Returns the vetted
/// socket addresses the connection must be pinned to.
async fn vet_destination(url: &Url, allow_local: bool) -> Result<Vec<SocketAddr>, ToolError> {
    let port = url
        .port_or_known_default()
        .ok_or_else(|| ToolError::InvalidArguments("the URL has no usable port".into()))?;
    let addrs: Vec<SocketAddr> = match literal_ip(url) {
        Some(ip) => vec![SocketAddr::new(ip, port)],
        None => {
            let host = url.host_str().unwrap_or_default().to_string();
            tokio::net::lookup_host((host.as_str(), port))
                .await
                .map_err(|e| ToolError::Network(format!("could not resolve {host}: {e}")))?
                .collect()
        }
    };
    if addrs.is_empty() {
        return Err(ToolError::Network(format!(
            "{} did not resolve to any address",
            url.host_str().unwrap_or_default()
        )));
    }
    if !allow_local {
        // One non-public answer taints the whole name: mixed answers are a rebinding tell.
        if let Some(bad) = addrs.iter().find(|a| !is_public_ip(a.ip())) {
            return Err(ToolError::BlockedAddress(format!(
                "{} resolves to {}, a private, loopback or link-local address; fetching it requires the {} permission",
                url.host_str().unwrap_or_default(),
                bad.ip(),
                perm::HTTP_LOCAL
            )));
        }
    }
    Ok(addrs)
}

fn net_error(e: reqwest::Error, limit: Duration) -> ToolError {
    if e.is_timeout() {
        ToolError::Timeout(limit)
    } else {
        ToolError::Network(e.without_url().to_string())
    }
}

/// Query strings can carry tokens; keep them out of summaries and audit rows.
fn redacted(url: &Url) -> String {
    let mut shown = url.clone();
    if shown.query().is_some() {
        shown.set_query(Some("..."));
    }
    shown.set_fragment(None);
    shown.to_string()
}

#[async_trait]
impl Tool for HttpFetch {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn assess(&self, _ctx: &ToolContext, args: &Value) -> Result<CallAssessment, ToolError> {
        let url = parse_url(str_arg(args, "url")?)?;
        // Literal local addresses are known without DNS, so the permission can
        // be demanded up front; names are vetted after resolution in execute.
        let literal_local = literal_ip(&url).is_some_and(|ip| !is_public_ip(ip));
        let extra_permissions = if literal_local {
            vec![perm::HTTP_LOCAL.to_string()]
        } else {
            Vec::new()
        };
        Ok(CallAssessment {
            risk: self.descriptor.risk,
            extra_permissions,
            summary: format!("GET {}", redacted(&url)),
        })
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let original = parse_url(str_arg(&args, "url")?)?;
        let max_bytes = opt_u64(&args, "max_bytes")
            .unwrap_or(DEFAULT_MAX_BYTES)
            .min(MAX_MAX_BYTES) as usize;
        let limit = Duration::from_secs(
            opt_u64(&args, "timeout_secs")
                .unwrap_or(DEFAULT_TIMEOUT_SECS)
                .clamp(1, MAX_TIMEOUT_SECS),
        );
        let allow_local = ctx.has_permission(perm::HTTP_LOCAL);
        let deadline = Instant::now() + limit;

        let mut url = original.clone();
        let mut redirects = 0usize;
        let mut response = loop {
            let addrs = vet_destination(&url, allow_local).await?;
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .filter(|d| !d.is_zero())
                .ok_or(ToolError::Timeout(limit))?;
            let mut builder = reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .no_proxy()
                .timeout(remaining)
                .connect_timeout(remaining.min(Duration::from_secs(10)))
                .user_agent("AmericanAI-http-fetch/1.0");
            if literal_ip(&url).is_none() {
                builder = builder.resolve_to_addrs(url.host_str().unwrap_or_default(), &addrs);
            }
            let client = builder
                .build()
                .map_err(|e| ToolError::Network(format!("could not build HTTP client: {e}")))?;
            let response = client
                .get(url.clone())
                .send()
                .await
                .map_err(|e| net_error(e, limit))?;

            if !response.status().is_redirection() {
                break response;
            }
            let Some(location) = response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
            else {
                break response;
            };
            if redirects >= MAX_REDIRECTS {
                return Err(ToolError::Network(format!(
                    "stopped after {MAX_REDIRECTS} redirects"
                )));
            }
            let next = url
                .join(location)
                .map_err(|e| ToolError::Network(format!("invalid redirect target: {e}")))?;
            // The redirect target gets the same scrutiny as the original URL.
            url = parse_url(next.as_str())
                .map_err(|e| ToolError::Network(format!("refused redirect: {e}")))?;
            redirects += 1;
        };

        let status = response.status();
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let mut body: Vec<u8> = Vec::new();
        let mut truncated = false;
        while let Some(chunk) = response.chunk().await.map_err(|e| net_error(e, limit))? {
            let room = max_bytes - body.len();
            if chunk.len() > room {
                body.extend_from_slice(&chunk[..room]);
                truncated = true;
                break;
            }
            body.extend_from_slice(&chunk);
        }

        let binary = body.iter().take(8192).any(|b| *b == 0);
        let text = if binary {
            format!(
                "[binary content omitted: {} bytes received, content-type {content_type:?}]",
                body.len()
            )
        } else {
            String::from_utf8_lossy(&body).into_owned()
        };
        let mut content = format!(
            "HTTP {} {}\ncontent-type: {content_type}\n\n{text}",
            status.as_u16(),
            redacted(&url)
        );
        if truncated {
            content.push_str(&format!(
                "\n[... response truncated at {max_bytes} bytes ...]"
            ));
        }
        Ok(ToolOutput::text(content)
            .with_data(json!({
                "status": status.as_u16(),
                "ok": status.is_success(),
                "url": redacted(&original),
                "final_url": redacted(&url),
                "redirects": redirects,
                "content_type": content_type,
                "bytes": body.len(),
                "binary": binary,
                "truncated": truncated,
            }))
            .untrusted()
            .truncated(truncated))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::descriptor::PermissionSet;
    use crate::workspace::Workspace;
    use aai_core::id::{EmployeeId, RunId};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn ctx(perms: &[&str]) -> (tempfile::TempDir, ToolContext) {
        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        let permissions: PermissionSet = perms.iter().copied().collect();
        (
            dir,
            ToolContext::new(RunId::new(), EmployeeId::new(), ws).with_permissions(permissions),
        )
    }

    /// A tiny loopback HTTP server: no network access needed.
    async fn serve() -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut request = Vec::new();
                    let mut buf = [0u8; 1024];
                    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                        match socket.read(&mut buf).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => request.extend_from_slice(&buf[..n]),
                        }
                    }
                    let request = String::from_utf8_lossy(&request).into_owned();
                    let path = request.split_whitespace().nth(1).unwrap_or("/").to_string();
                    let reply = |status: &str, headers: &str, body: &[u8]| {
                        let mut out = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n", body.len()).into_bytes();
                        out.extend_from_slice(body);
                        out
                    };
                    let response = match path.as_str() {
                        "/hello" => reply(
                            "200 OK",
                            "Content-Type: text/plain\r\n",
                            b"hello from loopback",
                        ),
                        "/big" => reply(
                            "200 OK",
                            "Content-Type: text/plain\r\n",
                            "0123456789".repeat(5000).as_bytes(),
                        ),
                        "/binary" => reply(
                            "200 OK",
                            "Content-Type: application/octet-stream\r\n",
                            &[0u8, 1, 2, 3, 0, 255],
                        ),
                        "/redirect" => reply("302 Found", "Location: /hello\r\n", b""),
                        "/loop" => reply("302 Found", "Location: /loop\r\n", b""),
                        "/to-file" => {
                            reply("302 Found", "Location: file:///C:/Windows/win.ini\r\n", b"")
                        }
                        "/echo-method" => reply(
                            "200 OK",
                            "Content-Type: text/plain\r\n",
                            request.lines().next().unwrap_or("").as_bytes(),
                        ),
                        "/hang" => {
                            tokio::time::sleep(Duration::from_secs(30)).await;
                            return;
                        }
                        _ => reply("404 Not Found", "Content-Type: text/plain\r\n", b"nope"),
                    };
                    let _ = socket.write_all(&response).await;
                    let _ = socket.shutdown().await;
                });
            }
        });
        addr
    }

    #[test]
    fn address_classification() {
        let local = [
            "127.0.0.1",
            "127.8.8.8",
            "10.0.0.1",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.1.1",
            "169.254.169.254",
            "0.0.0.0",
            "100.64.0.1",
            "192.0.0.1",
            "192.0.2.1",
            "198.18.0.1",
            "198.51.100.7",
            "203.0.113.9",
            "224.0.0.1",
            "240.0.0.1",
            "255.255.255.255",
            "::1",
            "::",
            "fe80::1",
            "fc00::1",
            "fd12:3456::1",
            "ff02::1",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
            "::ffff:169.254.169.254",
            "::127.0.0.1",
            "64:ff9b::7f00:1",
            "64:ff9b::a00:1",
            "2002:7f00:1::1",
            "2002:c0a8:101::1",
            "2001:db8::1",
            "fec0::1",
        ];
        for ip in local {
            assert!(
                !is_public_ip(ip.parse().unwrap()),
                "{ip} must be treated as local"
            );
        }
        let public = [
            "1.1.1.1",
            "8.8.8.8",
            "93.184.216.34",
            "172.32.0.1",
            "100.128.0.1",
            "2606:4700:4700::1111",
            "::ffff:8.8.8.8",
            "64:ff9b::808:808",
        ];
        for ip in public {
            assert!(is_public_ip(ip.parse().unwrap()), "{ip} is public");
        }
    }

    #[test]
    fn rejects_non_http_schemes_credentials_and_garbage() {
        for url in [
            "file:///C:/Windows/win.ini",
            "ftp://example.com/x",
            "data:text/plain,hi",
            "javascript:alert(1)",
            "gopher://x",
            "not a url",
            "//example.com",
        ] {
            assert!(
                matches!(parse_url(url), Err(ToolError::InvalidArguments(_))),
                "{url}"
            );
        }
        assert!(matches!(
            parse_url("https://user:pw@example.com/"),
            Err(ToolError::InvalidArguments(_))
        ));
        assert!(matches!(
            parse_url("https://token@example.com/"),
            Err(ToolError::InvalidArguments(_))
        ));
        assert!(parse_url("https://example.com/path?q=1").is_ok());
    }

    #[tokio::test]
    async fn blocks_local_destinations_without_the_permission() {
        let server = serve().await;
        let (_d, ctx) = ctx(&[perm::HTTP_FETCH]);
        let tool = HttpFetch::new();
        let urls = [
            format!("http://127.0.0.1:{}/hello", server.port()),
            format!("http://localhost:{}/hello", server.port()),
            format!("http://[::1]:{}/hello", server.port()),
            format!("http://[::ffff:127.0.0.1]:{}/hello", server.port()),
            // Alternative spellings of 127.0.0.1 that URL parsing normalises.
            format!("http://2130706433:{}/hello", server.port()),
            format!("http://0x7f.0.0.1:{}/hello", server.port()),
            format!("http://127.1:{}/hello", server.port()),
            "http://169.254.169.254/latest/meta-data/".to_string(),
            "http://10.0.0.1/".to_string(),
            "http://192.168.1.1/admin".to_string(),
            "http://0.0.0.0/".to_string(),
        ];
        for url in urls {
            let err = tool.execute(&ctx, json!({"url": url})).await.unwrap_err();
            assert!(
                matches!(err, ToolError::BlockedAddress(_)),
                "{url} => {err:?}"
            );
        }
    }

    #[test]
    fn literal_local_addresses_demand_the_permission_at_assessment() {
        let (_d, ctx) = ctx(&[perm::HTTP_FETCH]);
        let tool = HttpFetch::new();
        let a = tool
            .assess(&ctx, &json!({"url": "http://127.0.0.1:8080/x?token=abc"}))
            .unwrap();
        assert_eq!(a.extra_permissions, vec![perm::HTTP_LOCAL.to_string()]);
        assert!(
            !a.summary.contains("abc"),
            "query strings are kept out of summaries: {}",
            a.summary
        );
        let a = tool
            .assess(&ctx, &json!({"url": "https://example.com/"}))
            .unwrap();
        assert!(a.extra_permissions.is_empty());
        assert_eq!(a.risk, RiskLevel::Low);
    }

    #[tokio::test]
    async fn fetches_from_loopback_when_local_endpoints_are_permitted() {
        let server = serve().await;
        let (_d, ctx) = ctx(&[perm::HTTP_FETCH, perm::HTTP_LOCAL]);
        let tool = HttpFetch::new();
        let out = tool
            .execute(
                &ctx,
                json!({"url": format!("http://127.0.0.1:{}/hello", server.port())}),
            )
            .await
            .unwrap();
        assert!(out.untrusted, "web content is always untrusted");
        assert_eq!(out.data["status"], 200);
        assert!(
            out.content.ends_with("hello from loopback"),
            "{}",
            out.content
        );

        // A hostname goes through resolution and address pinning.
        let out = tool
            .execute(
                &ctx,
                json!({"url": format!("http://localhost:{}/echo-method", server.port())}),
            )
            .await
            .unwrap();
        assert!(out.content.contains("GET /echo-method"), "{}", out.content);

        let out = tool
            .execute(
                &ctx,
                json!({"url": format!("http://127.0.0.1:{}/missing", server.port())}),
            )
            .await
            .unwrap();
        assert_eq!(out.data["status"], 404);
        assert_eq!(out.data["ok"], false);
    }

    #[tokio::test]
    async fn caps_the_response_size() {
        let server = serve().await;
        let (_d, ctx) = ctx(&[perm::HTTP_FETCH, perm::HTTP_LOCAL]);
        let out = HttpFetch::new().execute(&ctx, json!({"url": format!("http://127.0.0.1:{}/big", server.port()), "max_bytes": 1000})).await.unwrap();
        assert!(out.truncated);
        assert_eq!(out.data["bytes"], 1000);
        assert!(
            out.content
                .contains("[... response truncated at 1000 bytes ...]")
        );
    }

    #[tokio::test]
    async fn binary_bodies_are_not_returned() {
        let server = serve().await;
        let (_d, ctx) = ctx(&[perm::HTTP_FETCH, perm::HTTP_LOCAL]);
        let out = HttpFetch::new()
            .execute(
                &ctx,
                json!({"url": format!("http://127.0.0.1:{}/binary", server.port())}),
            )
            .await
            .unwrap();
        assert_eq!(out.data["binary"], true);
        assert!(out.content.contains("[binary content omitted: 6 bytes"));
    }

    #[tokio::test]
    async fn redirects_are_followed_and_each_hop_is_vetted() {
        let server = serve().await;
        let (_d, ctx) = ctx(&[perm::HTTP_FETCH, perm::HTTP_LOCAL]);
        let tool = HttpFetch::new();
        let base = format!("http://127.0.0.1:{}", server.port());

        let out = tool
            .execute(&ctx, json!({"url": format!("{base}/redirect")}))
            .await
            .unwrap();
        assert_eq!(out.data["redirects"], 1);
        assert!(out.content.ends_with("hello from loopback"));

        let err = tool
            .execute(&ctx, json!({"url": format!("{base}/to-file")}))
            .await
            .unwrap_err();
        assert!(
            matches!(err, ToolError::Network(ref m) if m.contains("refused redirect")),
            "{err:?}"
        );

        let err = tool
            .execute(&ctx, json!({"url": format!("{base}/loop")}))
            .await
            .unwrap_err();
        assert!(
            matches!(err, ToolError::Network(ref m) if m.contains("redirects")),
            "{err:?}"
        );
    }

    #[tokio::test]
    async fn enforces_the_time_limit() {
        let server = serve().await;
        let (_d, ctx) = ctx(&[perm::HTTP_FETCH, perm::HTTP_LOCAL]);
        let started = Instant::now();
        let err = HttpFetch::new().execute(&ctx, json!({"url": format!("http://127.0.0.1:{}/hang", server.port()), "timeout_secs": 1})).await.unwrap_err();
        assert!(matches!(err, ToolError::Timeout(_)), "{err:?}");
        assert!(started.elapsed() < Duration::from_secs(10));
    }
}
