//! The slice of the GitHub REST API this crate reads, and the same for
//! Forgejo.
//!
//! `aai-git`'s `ApiClient` is crate-private, so [`GitHubApi`] is a small
//! trait here with [`RestGitHub`] built on the same stack (reqwest + rustls,
//! no redirects followed with the token, versioned headers). See WIRING.md:
//! this should move into `aai-git` once its client is public.
//!
//! A client also says which kind of server it talks to ([`Host`]): the
//! callers ask a Forgejo server Forgejo's own questions (see `forgejo.rs`),
//! never GitHub's paths.
//!
//! Read-only by construction: the only method is GET.

use crate::error::{CiError, CiResult, truncate};
use aai_git::RepoRef;
use async_trait::async_trait;
use chrono::{DateTime, TimeZone, Utc};
use reqwest::header::{HeaderMap, HeaderValue};
use serde_json::Value;
use std::time::Duration;

const API_VERSION: &str = "2022-11-28";
/// Largest JSON body read from the API.
const MAX_JSON_BYTES: usize = 8 * 1024 * 1024;

/// Result of a conditional GET.
#[derive(Debug, Clone, PartialEq)]
pub enum Fetched {
    /// 304: the resource did not change since `etag`.
    NotModified,
    Fresh {
        json: Value,
        etag: Option<String>,
    },
}

/// The end of a job log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogTail {
    pub text: String,
    /// The log was longer than what was kept.
    pub truncated: bool,
}

/// The kind of server a client talks to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Host {
    #[default]
    GitHub,
    /// Any Forgejo instance; paths are under its `/api/v1`.
    Forgejo,
}

impl Host {
    /// The name people know it by, for messages.
    pub fn name(self) -> &'static str {
        match self {
            Self::GitHub => "GitHub",
            Self::Forgejo => "Forgejo",
        }
    }
}

#[async_trait]
pub trait GitHubApi: Send + Sync {
    /// Which server this is; GitHub unless said otherwise.
    fn host(&self) -> Host {
        Host::GitHub
    }
    /// GET an API path (`/repos/…`), conditional on `etag` when given.
    async fn get_json(&self, path: &str, etag: Option<&str>) -> CiResult<Fetched>;
    /// At most the last `max_bytes` of a job's log. Never more is held in memory.
    async fn job_log_tail(
        &self,
        repo: &RepoRef,
        job_id: u64,
        max_bytes: usize,
    ) -> CiResult<LogTail>;
}

/// [`GitHubApi`] over the REST API (github.com or Enterprise `/api/v3`), or
/// over a Forgejo server's API ([`RestGitHub::forgejo`]).
pub struct RestGitHub {
    http: reqwest::Client,
    base: String,
    auth: HeaderValue,
    host: Host,
    /// Most bytes downloaded for one log when the server ignores `Range`.
    max_log_download: usize,
}

impl RestGitHub {
    pub fn new(base_url: &str, token: &str) -> CiResult<Self> {
        Self::build(base_url, token, Host::GitHub)
    }

    /// A Forgejo server. `api_base` is the API address as `aai_git`'s
    /// `forgejo_api_base` makes it (`https://host[/path]/api/v1`). The token
    /// is sent as `Authorization: token …` (Forgejo's API usage docs).
    pub fn forgejo(api_base: &str, token: &str) -> CiResult<Self> {
        Self::build(api_base, token, Host::Forgejo)
    }

    fn build(base_url: &str, token: &str, host: Host) -> CiResult<Self> {
        let base = base_url.trim().trim_end_matches('/').to_string();
        // Plain http would send the token in cleartext: only a loopback
        // stand-in (tests, local proxies) may use it.
        if !(base.starts_with("https://") || is_loopback_http(&base)) {
            return Err(CiError::invalid(format!(
                "the {} API address must start with https:// (http:// only for a loopback address)",
                host.name()
            )));
        }
        if token.trim().is_empty() {
            return Err(CiError::MissingCredential("empty access token".into()));
        }
        let scheme = match host {
            Host::GitHub => "Bearer",
            Host::Forgejo => "token",
        };
        let mut auth = HeaderValue::from_str(&format!("{scheme} {}", token.trim()))
            .map_err(|_| CiError::invalid("the access token is not a valid header value"))?;
        auth.set_sensitive(true);
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(60))
            // Never follow a redirect with the Authorization header attached.
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("RivoBot/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| CiError::Network(format!("could not build HTTP client: {e}")))?;
        Ok(Self {
            http,
            base,
            auth,
            host,
            max_log_download: 16 * 1024 * 1024,
        })
    }

    pub fn with_max_log_download(mut self, bytes: usize) -> Self {
        self.max_log_download = bytes.max(1024);
        self
    }

    fn api_get(&self, path: &str) -> reqwest::RequestBuilder {
        let rb = self
            .http
            .get(format!("{}{path}", self.base))
            .header(reqwest::header::AUTHORIZATION, self.auth.clone());
        match self.host {
            Host::GitHub => rb
                .header(reqwest::header::ACCEPT, "application/vnd.github+json")
                .header("x-github-api-version", API_VERSION),
            Host::Forgejo => rb.header(reqwest::header::ACCEPT, "application/json"),
        }
    }

    /// A log redirect target. It carries its own signature, so the token is
    /// not sent; it must be https (http only when the API itself is http, i.e.
    /// a local stand-in).
    fn check_redirect(&self, location: &str) -> CiResult<()> {
        let ok = location.starts_with("https://")
            || (is_loopback_http(&self.base) && is_loopback_http(location));
        if ok {
            Ok(())
        } else {
            Err(CiError::Decode(
                "log redirect to a non-https location".into(),
            ))
        }
    }
}

#[async_trait]
impl GitHubApi for RestGitHub {
    fn host(&self) -> Host {
        self.host
    }

    async fn get_json(&self, path: &str, etag: Option<&str>) -> CiResult<Fetched> {
        if !path.starts_with('/') {
            return Err(CiError::invalid("API path must start with /"));
        }
        let mut rb = self.api_get(path);
        if let Some(etag) = etag {
            rb = rb.header(reqwest::header::IF_NONE_MATCH, etag);
        }
        let resp = rb.send().await.map_err(network)?;
        let status = resp.status().as_u16();
        let headers = resp.headers().clone();
        if status == 304 {
            return Ok(Fetched::NotModified);
        }
        let (body, cut) = read_capped(resp, MAX_JSON_BYTES).await?;
        if !(200..300).contains(&status) {
            return Err(classify(
                status,
                &headers,
                &String::from_utf8_lossy(&body),
                Utc::now(),
            ));
        }
        if cut {
            return Err(CiError::Decode("API response too large".into()));
        }
        let json = if body.iter().all(u8::is_ascii_whitespace) {
            Value::Null
        } else {
            serde_json::from_slice(&body)?
        };
        Ok(Fetched::Fresh {
            json,
            etag: header(&headers, "etag"),
        })
    }

    async fn job_log_tail(
        &self,
        repo: &RepoRef,
        job_id: u64,
        max_bytes: usize,
    ) -> CiResult<LogTail> {
        if self.host == Host::Forgejo {
            // Forgejo's API has no job log route; its failures are read from
            // commit statuses instead.
            return Err(CiError::NotFound("Forgejo has no job log API".into()));
        }
        let path = format!(
            "/repos/{}/{}/actions/jobs/{job_id}/logs",
            enc(&repo.owner),
            enc(&repo.name)
        );
        let range = format!("bytes=-{}", max_bytes.max(1));
        let first = self.api_get(&path).send().await.map_err(network)?;
        let status = first.status().as_u16();
        let resp = if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let location = header(first.headers(), "location")
                .ok_or_else(|| CiError::Decode("log redirect without a location".into()))?;
            self.check_redirect(&location)?;
            self.http
                .get(location)
                .header(reqwest::header::RANGE, range)
                .send()
                .await
                .map_err(network)?
        } else {
            first
        };
        let status = resp.status().as_u16();
        if status == 416 {
            return Ok(LogTail {
                text: String::new(),
                truncated: false,
            });
        }
        if !(200..300).contains(&status) {
            let headers = resp.headers().clone();
            let (body, _) = read_capped(resp, 64 * 1024).await?;
            return Err(classify(
                status,
                &headers,
                &String::from_utf8_lossy(&body),
                Utc::now(),
            ));
        }
        // 206: the server honoured Range. 200: it sent everything; keep the tail.
        let partial = status == 206;
        let (bytes, cut) = read_tail(resp, max_bytes, self.max_log_download).await?;
        let truncated = partial || cut;
        let mut text = String::from_utf8_lossy(&bytes).into_owned();
        if truncated && let Some(nl) = text.find('\n') {
            // The first line is probably cut mid-way.
            text.drain(..=nl);
        }
        Ok(LogTail { text, truncated })
    }
}

/// Read a body up to `cap` bytes. Returns (bytes, whether it was longer).
async fn read_capped(mut resp: reqwest::Response, cap: usize) -> CiResult<(Vec<u8>, bool)> {
    let mut out = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(network)? {
        if out.len() + chunk.len() > cap {
            let room = cap - out.len();
            out.extend_from_slice(&chunk[..room]);
            return Ok((out, true));
        }
        out.extend_from_slice(&chunk);
    }
    Ok((out, false))
}

/// Keep the last `keep` bytes of a body, downloading at most `max_download`.
async fn read_tail(
    mut resp: reqwest::Response,
    keep: usize,
    max_download: usize,
) -> CiResult<(Vec<u8>, bool)> {
    let mut buf: Vec<u8> = Vec::new();
    let mut total = 0usize;
    let mut cut = false;
    while let Some(chunk) = resp.chunk().await.map_err(network)? {
        total += chunk.len();
        buf.extend_from_slice(&chunk);
        if buf.len() > keep.saturating_mul(2) {
            let excess = buf.len() - keep;
            buf.drain(..excess);
            cut = true;
        }
        if total >= max_download {
            cut = true;
            break;
        }
    }
    if buf.len() > keep {
        let excess = buf.len() - keep;
        buf.drain(..excess);
        cut = true;
    }
    Ok((buf, cut))
}

/// `http://` to 127.0.0.0/8, `::1` or `localhost`.
pub(crate) fn is_loopback_http(url: &str) -> bool {
    let Ok(u) = reqwest::Url::parse(url) else {
        return false;
    };
    if u.scheme() != "http" {
        return false;
    }
    let Some(host) = u.host_str() else {
        return false;
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

fn network(e: reqwest::Error) -> CiError {
    // Without the URL: a signed log URL must never reach an error or a log.
    let e = e.without_url();
    if e.is_timeout() {
        CiError::Network("request timed out".into())
    } else {
        CiError::Network(e.to_string())
    }
}

fn header(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
}

/// Map an error response to a typed error. Rate limits: 429, or 403 with
/// `x-ratelimit-remaining: 0` / `retry-after` / a "rate limit" message.
pub(crate) fn classify(
    status: u16,
    headers: &HeaderMap,
    body: &str,
    now: DateTime<Utc>,
) -> CiError {
    let message = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v["message"].as_str().map(str::to_string))
        .unwrap_or_else(|| body.trim().to_string());
    let message = truncate(&message, 300);
    let retry_after = header(headers, "retry-after").and_then(|v| v.trim().parse::<i64>().ok());
    let remaining =
        header(headers, "x-ratelimit-remaining").and_then(|v| v.trim().parse::<u64>().ok());
    let reset = header(headers, "x-ratelimit-reset")
        .and_then(|v| v.trim().parse::<i64>().ok())
        .and_then(|s| Utc.timestamp_opt(s, 0).single());
    let limited = status == 429
        || (status == 403
            && (remaining == Some(0)
                || retry_after.is_some()
                || message.to_ascii_lowercase().contains("rate limit")));
    if limited {
        let reset_at = match retry_after {
            Some(s) => Some(now + chrono::Duration::seconds(s.clamp(0, 86_400))),
            None => reset,
        };
        return CiError::RateLimited { reset_at };
    }
    match status {
        401 => CiError::Auth(message),
        403 => CiError::Forbidden(message),
        404 | 410 => CiError::NotFound(message),
        _ => CiError::Http { status, message },
    }
}

/// Percent-encode a path segment.
pub fn enc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `/repos/{owner}/{name}`, encoded.
pub fn repo_path(repo: &RepoRef) -> String {
    format!("/repos/{}/{}", enc(&repo.owner), enc(&repo.name))
}

#[cfg(test)]
#[path = "api_tests.rs"]
mod tests;
