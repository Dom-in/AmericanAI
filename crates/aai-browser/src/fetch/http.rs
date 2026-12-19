//! The pinned HTTP client: one GET per hop, content-type checks and capped body reads.

use crate::ratelimit::HostPermit;
use crate::ssrf::PinnedTarget;
use crate::{BrowserError, BrowserResult};
use reqwest::header::{
    ACCEPT, ACCEPT_ENCODING, CONTENT_ENCODING, CONTENT_TYPE, IF_MODIFIED_SINCE, IF_NONE_MATCH,
};
use std::io::Read;
use std::time::Duration;
use url::Url;

use super::{ContentType, FetchTrace, Fetcher};

const ACCEPT_VALUE: &str =
    "text/html,application/xhtml+xml,text/plain;q=0.9,application/json;q=0.9,*/*;q=0.1";

impl Fetcher {
    /// Send one GET to an already-checked target. The connection can only go to `target.addrs`.
    pub(super) async fn send(
        &self,
        url: &Url,
        target: &PinnedTarget,
        validators: Option<(Option<String>, Option<String>)>,
        total: Duration,
        trace: &mut FetchTrace,
    ) -> BrowserResult<(reqwest::Response, HostPermit)> {
        let permit = self.limiter.acquire(&target.host).await?;
        if permit.waited >= Duration::from_millis(5) {
            trace.note(
                "rate_limit",
                "waited",
                format!("{} ms for {}", permit.waited.as_millis(), target.host),
            );
        }
        let mut builder = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .connect_timeout(self.cfg.limits.connect_timeout)
            .timeout(total)
            .user_agent(self.cfg.user_agent.as_str());
        if !target.ip_literal {
            // Pin: the client may only use the addresses that passed the policy.
            builder = builder.resolve_to_addrs(&target.host, &target.addrs);
        }
        let client = builder
            .build()
            .map_err(|e| BrowserError::Network(format!("http client: {e}")))?;
        let mut rb = client
            .get(url.clone())
            .header(ACCEPT, ACCEPT_VALUE)
            .header(ACCEPT_ENCODING, "gzip");
        if let Some((etag, last_modified)) = validators {
            if let Some(etag) = etag {
                rb = rb.header(IF_NONE_MATCH, etag);
            }
            if let Some(lm) = last_modified {
                rb = rb.header(IF_MODIFIED_SINCE, lm);
            }
        }
        let resp = rb.send().await.map_err(|e| net_err(url, total, &e))?;
        Ok((resp, permit))
    }

    pub(super) fn check_content_type(
        &self,
        resp: &reqwest::Response,
        trace: &mut FetchTrace,
    ) -> BrowserResult<ContentType> {
        let raw = header_string(resp, CONTENT_TYPE).unwrap_or_default();
        let ct = parse_content_type(&raw);
        let allowed = &self.cfg.allowed_content_types;
        let listed = |m: &str| allowed.iter().any(|a| a.eq_ignore_ascii_case(m));
        let ok = !ct.mime.is_empty()
            && (listed(&ct.mime)
                || (ct.mime.ends_with("+json") && listed("application/json"))
                || (ct.mime.ends_with("+xml") && listed("application/xml")));
        if ok {
            trace.note("content_type", "allowed", ct.mime.clone());
            Ok(ct)
        } else {
            trace.note(
                "content_type",
                "blocked",
                format!("{raw:?} is not on the allowlist"),
            );
            Err(BrowserError::ContentTypeNotAllowed { content_type: raw })
        }
    }
}

pub(super) fn ttl_chrono(ttl: Duration) -> chrono::Duration {
    chrono::Duration::from_std(ttl).unwrap_or(chrono::Duration::MAX)
}

pub(super) fn header_string(
    resp: &reqwest::Response,
    name: reqwest::header::HeaderName,
) -> Option<String> {
    resp.headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub(super) fn parse_content_type(raw: &str) -> ContentType {
    let mut parts = raw.split(';');
    let mime = parts.next().unwrap_or("").trim().to_ascii_lowercase();
    let charset = parts.find_map(|p| {
        let (k, v) = p.split_once('=')?;
        k.trim()
            .eq_ignore_ascii_case("charset")
            .then(|| v.trim().trim_matches('"').to_ascii_lowercase())
    });
    ContentType {
        mime,
        charset: charset.filter(|c| !c.is_empty()),
    }
}

pub(super) fn net_err(url: &Url, total: Duration, e: &reqwest::Error) -> BrowserError {
    if e.is_timeout() {
        return BrowserError::Timeout {
            url: url.to_string(),
            after_ms: u64::try_from(total.as_millis()).unwrap_or(u64::MAX),
        };
    }
    // reqwest's Display hides the cause; walk the chain so the audit record is useful.
    let mut msg = e.to_string();
    let mut source = std::error::Error::source(e);
    while let Some(s) = source {
        msg.push_str(": ");
        msg.push_str(&s.to_string());
        source = s.source();
    }
    BrowserError::Network(msg)
}

/// Read a response body with a hard cap, enforced while streaming, and decode
/// gzip with the same cap on the decoded size. Returns the body and whether it
/// was truncated.
pub(crate) async fn read_body(
    resp: &mut reqwest::Response,
    max: u64,
    truncate: bool,
    total: Duration,
) -> BrowserResult<(Vec<u8>, bool)> {
    let encoding = resp
        .headers()
        .get(CONTENT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default();
    let gzip = match encoding.as_str() {
        "" | "identity" => false,
        "gzip" | "x-gzip" => true,
        other => return Err(BrowserError::UnsupportedEncoding(other.to_string())),
    };
    if !truncate && resp.content_length().is_some_and(|len| len > max) {
        return Err(BrowserError::BodyTooLarge { limit: max });
    }
    let cap = usize::try_from(max).unwrap_or(usize::MAX);
    let mut wire: Vec<u8> = Vec::new();
    let mut truncated = false;
    let url = resp.url().clone();
    while let Some(chunk) = resp.chunk().await.map_err(|e| net_err(&url, total, &e))? {
        let room = cap - wire.len();
        if chunk.len() > room {
            if !truncate {
                return Err(BrowserError::BodyTooLarge { limit: max });
            }
            wire.extend_from_slice(&chunk[..room]);
            truncated = true;
            break;
        }
        wire.extend_from_slice(&chunk);
    }
    if !gzip {
        return Ok((wire, truncated));
    }
    let mut out = Vec::new();
    // Read at most one byte past the cap so an over-limit stream is detectable
    // without ever inflating more than cap + 1 bytes.
    let mut limited = flate2::read::GzDecoder::new(wire.as_slice()).take(max.saturating_add(1));
    if let Err(e) = limited.read_to_end(&mut out) {
        // A stream cut at the wire limit ends abruptly; keep what decoded.
        if !truncated {
            return Err(BrowserError::Network(format!("invalid gzip body: {e}")));
        }
    }
    if out.len() > cap {
        if !truncate {
            return Err(BrowserError::DecompressionLimit { limit: max });
        }
        out.truncate(cap);
        truncated = true;
    }
    Ok((out, truncated))
}
