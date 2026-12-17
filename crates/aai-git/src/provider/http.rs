//! HTTP plumbing shared by REST providers: one request path, error
//! classification, rate-limit headers, `Link` pagination and ETags.

use crate::error::{GitError, GitResult, truncate};
use chrono::{DateTime, TimeZone, Utc};
use reqwest::Method;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde_json::Value;
use std::time::Duration;

/// Shared HTTP client. Redirects are not followed: an API redirect to another
/// host must never carry the Authorization header along.
pub(crate) fn client() -> GitResult<reqwest::Client> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(60))
        .pool_idle_timeout(Duration::from_secs(90))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("AmericanAI/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| GitError::Network(format!("could not build HTTP client: {e}")))
}

pub(crate) struct ApiResponse {
    pub status: u16,
    /// Parsed body; `Null` for empty bodies (204, 304).
    pub json: Value,
    /// `rel="next"` URL from the `Link` header.
    pub next: Option<String>,
    pub etag: Option<String>,
}

/// Authenticated JSON client bound to one API base URL.
pub(crate) struct ApiClient {
    http: reqwest::Client,
    base: String,
    headers: HeaderMap,
}

impl ApiClient {
    /// `extra_headers` are sent on every request (API version, Accept, …).
    pub fn new(
        http: reqwest::Client,
        base_url: &str,
        authorization: &str,
        extra_headers: &[(&'static str, &'static str)],
    ) -> GitResult<Self> {
        let base = base_url.trim().trim_end_matches('/').to_string();
        if !(base.starts_with("https://") || base.starts_with("http://")) {
            return Err(GitError::invalid(
                "provider base URL must start with https:// (or http:// for a local server)",
            ));
        }
        let mut headers = HeaderMap::new();
        let mut auth = HeaderValue::from_str(authorization).map_err(|_| {
            GitError::invalid(
                "the access token contains characters that are not valid in an HTTP header",
            )
        })?;
        auth.set_sensitive(true);
        headers.insert(reqwest::header::AUTHORIZATION, auth);
        for (k, v) in extra_headers {
            headers.insert(HeaderName::from_static(k), HeaderValue::from_static(v));
        }
        Ok(Self {
            http,
            base,
            headers,
        })
    }

    /// Resolve a path (`/repos/…`) or a pagination cursor (absolute URL under the base).
    fn url(&self, path_or_url: &str) -> GitResult<String> {
        if path_or_url.starts_with('/') {
            return Ok(format!("{}{path_or_url}", self.base));
        }
        // A cursor is only followed when it stays on the configured API: the
        // token must not be sent anywhere else.
        match path_or_url.strip_prefix(&self.base) {
            Some(rest) if rest.starts_with('/') || rest.starts_with('?') => {
                Ok(path_or_url.to_string())
            }
            _ => Err(GitError::invalid(
                "pagination cursor does not belong to this provider's API",
            )),
        }
    }

    pub async fn get(&self, path_or_url: &str) -> GitResult<ApiResponse> {
        self.request(Method::GET, path_or_url, None, None).await
    }

    pub async fn send(&self, method: Method, path: &str, body: &Value) -> GitResult<ApiResponse> {
        self.request(method, path, Some(body), None).await
    }

    pub async fn request(
        &self,
        method: Method,
        path_or_url: &str,
        body: Option<&Value>,
        if_none_match: Option<&str>,
    ) -> GitResult<ApiResponse> {
        let url = self.url(path_or_url)?;
        let mut rb = self
            .http
            .request(method, &url)
            .headers(self.headers.clone());
        if let Some(etag) = if_none_match {
            rb = rb.header(reqwest::header::IF_NONE_MATCH, etag);
        }
        if let Some(body) = body {
            rb = rb.json(body);
        }
        let resp = rb.send().await.map_err(network_error)?;
        let status = resp.status().as_u16();
        let headers = resp.headers().clone();
        let etag = header(&headers, "etag");
        let next = header(&headers, "link").and_then(|l| next_link(&l));
        let text = resp.text().await.map_err(network_error)?;

        if status == 304 {
            return Ok(ApiResponse {
                status,
                json: Value::Null,
                next: None,
                etag,
            });
        }
        if (200..300).contains(&status) {
            let json = if text.trim().is_empty() {
                Value::Null
            } else {
                serde_json::from_str(&text)
                    .map_err(|e| GitError::Decode(format!("invalid JSON from provider: {e}")))?
            };
            return Ok(ApiResponse {
                status,
                json,
                next,
                etag,
            });
        }
        Err(classify(status, &headers, &text, Utc::now()))
    }
}

fn network_error(e: reqwest::Error) -> GitError {
    // `without_url`: a URL adds nothing the caller does not know and keeps
    // query strings out of logs.
    let e = e.without_url();
    if e.is_timeout() {
        GitError::Network("request timed out".into())
    } else {
        GitError::Network(e.to_string())
    }
}

fn header(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
}

/// Extract the `rel="next"` target from an RFC 8288 `Link` header.
pub(crate) fn next_link(link: &str) -> Option<String> {
    link.split(',').find_map(|part| {
        let (target, params) = part.split_once(';')?;
        let is_next = params.split(';').any(|p| {
            let p = p.trim();
            p == "rel=\"next\"" || p == "rel=next"
        });
        let url = target.trim().strip_prefix('<')?.strip_suffix('>')?;
        is_next.then(|| url.to_string())
    })
}

/// Human-readable message from an error body (`{"message": …, "errors": […]}`).
fn error_message(body: &str) -> String {
    let Ok(v) = serde_json::from_str::<Value>(body) else {
        return truncate(body.trim(), 300);
    };
    let mut msg = v["message"].as_str().unwrap_or_default().to_string();
    if let Some(errors) = v["errors"].as_array() {
        let details: Vec<String> = errors
            .iter()
            .filter_map(|e| match e {
                Value::String(s) => Some(s.clone()),
                Value::Object(_) => e["message"].as_str().map(str::to_string).or_else(|| {
                    let (field, code) = (e["field"].as_str()?, e["code"].as_str()?);
                    Some(format!("{field}: {code}"))
                }),
                _ => None,
            })
            .collect();
        if !details.is_empty() {
            msg = format!("{msg} ({})", details.join("; "));
        }
    }
    if msg.is_empty() {
        msg = truncate(body.trim(), 300);
    }
    truncate(&msg, 400)
}

/// Map an HTTP error response to a typed error.
///
/// Rate limits come in two shapes on GitHub: 429, or 403 with
/// `x-ratelimit-remaining: 0` (primary) / `retry-after` (secondary). Both
/// become `RateLimited` with the time the caller may try again.
pub(crate) fn classify(
    status: u16,
    headers: &HeaderMap,
    body: &str,
    now: DateTime<Utc>,
) -> GitError {
    let message = error_message(body);
    let retry_after = header(headers, "retry-after")
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map(Duration::from_secs);
    let remaining =
        header(headers, "x-ratelimit-remaining").and_then(|v| v.trim().parse::<u64>().ok());
    let reset = header(headers, "x-ratelimit-reset")
        .and_then(|v| v.trim().parse::<i64>().ok())
        .and_then(|s| Utc.timestamp_opt(s, 0).single());
    let mentions_limit = message.to_ascii_lowercase().contains("rate limit");

    if status == 429
        || (status == 403 && (remaining == Some(0) || retry_after.is_some() || mentions_limit))
    {
        let reset_at = match (retry_after, remaining, reset) {
            (Some(d), _, _) => chrono::Duration::from_std(d).ok().map(|d| now + d),
            (None, Some(0), Some(reset)) => Some(reset),
            (None, _, reset) => reset.filter(|_| status == 429),
        };
        return GitError::RateLimited {
            reset_at,
            retry_after,
        };
    }
    match status {
        401 => GitError::Auth(message),
        403 => GitError::Forbidden(message),
        404 | 410 => GitError::NotFound {
            entity: "provider resource",
            id: message,
        },
        405 | 409 => GitError::Conflict(message),
        422 | 400 => GitError::Validation(message),
        _ => GitError::Server { status, message },
    }
}

/// Percent-encode a path segment or query value (RFC 3986 unreserved characters pass through).
pub(crate) fn enc(s: &str) -> String {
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

/// Build `?a=1&b=2` from the parameters that are present.
pub(crate) fn query(params: &[(&str, Option<String>)]) -> String {
    let parts: Vec<String> = params
        .iter()
        .filter_map(|(k, v)| v.as_ref().map(|v| format!("{k}={}", enc(v))))
        .collect();
    if parts.is_empty() {
        String::new()
    } else {
        format!("?{}", parts.join("&"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(
                HeaderName::from_static(k),
                HeaderValue::from_str(v).unwrap(),
            );
        }
        h
    }

    #[test]
    fn link_header_parsing() {
        let l = r#"<https://api.example/repos?page=2>; rel="next", <https://api.example/repos?page=9>; rel="last""#;
        assert_eq!(
            next_link(l).as_deref(),
            Some("https://api.example/repos?page=2")
        );
        assert_eq!(
            next_link(r#"<https://api.example/repos?page=1>; rel="prev""#),
            None
        );
        assert_eq!(next_link(""), None);
    }

    #[test]
    fn classifies_statuses() {
        let now = Utc.timestamp_opt(1_000, 0).unwrap();
        let none = HeaderMap::new();
        assert!(
            matches!(classify(401, &none, r#"{"message":"Bad credentials"}"#, now), GitError::Auth(m) if m == "Bad credentials")
        );
        assert!(matches!(
            classify(
                403,
                &none,
                r#"{"message":"Resource not accessible by personal access token"}"#,
                now
            ),
            GitError::Forbidden(_)
        ));
        assert!(matches!(
            classify(404, &none, r#"{"message":"Not Found"}"#, now),
            GitError::NotFound { .. }
        ));
        assert!(matches!(
            classify(
                405,
                &none,
                r#"{"message":"Pull Request is not mergeable"}"#,
                now
            ),
            GitError::Conflict(_)
        ));
        assert!(matches!(
            classify(502, &none, "bad gateway", now),
            GitError::Server { status: 502, .. }
        ));
        let v = classify(
            422,
            &none,
            r#"{"message":"Validation Failed","errors":[{"resource":"PullRequest","code":"custom","message":"A pull request already exists"}]}"#,
            now,
        );
        assert!(
            matches!(&v, GitError::Validation(m) if m.contains("already exists")),
            "{v:?}"
        );
    }

    #[test]
    fn classifies_rate_limits_with_reset_time() {
        let now = Utc.timestamp_opt(1_000, 0).unwrap();
        // Primary limit: 403 + remaining 0 + reset epoch.
        let e = classify(
            403,
            &headers(&[
                ("x-ratelimit-remaining", "0"),
                ("x-ratelimit-reset", "4600"),
            ]),
            r#"{"message":"API rate limit exceeded"}"#,
            now,
        );
        assert!(
            matches!(e, GitError::RateLimited { reset_at: Some(t), retry_after: None } if t.timestamp() == 4600)
        );
        // Secondary limit: retry-after wins.
        let e = classify(
            403,
            &headers(&[("retry-after", "30")]),
            r#"{"message":"You have exceeded a secondary rate limit"}"#,
            now,
        );
        assert!(
            matches!(e, GitError::RateLimited { reset_at: Some(t), retry_after: Some(d) } if t.timestamp() == 1030 && d.as_secs() == 30)
        );
        // 429.
        assert!(matches!(
            classify(429, &HeaderMap::new(), "", now),
            GitError::RateLimited { reset_at: None, .. }
        ));
        // A plain 403 with quota left is a permission problem, not a rate limit.
        assert!(matches!(
            classify(
                403,
                &headers(&[("x-ratelimit-remaining", "4999")]),
                r#"{"message":"Must have admin rights"}"#,
                now
            ),
            GitError::Forbidden(_)
        ));
    }

    #[test]
    fn encoding_and_query() {
        assert_eq!(enc("a b/c&d=é"), "a%20b%2Fc%26d%3D%C3%A9");
        assert_eq!(
            query(&[
                ("state", Some("open".into())),
                ("labels", None),
                ("since", Some("2026-01-01T00:00:00Z".into()))
            ]),
            "?state=open&since=2026-01-01T00%3A00%3A00Z"
        );
        assert_eq!(query(&[("x", None)]), "");
    }

    #[test]
    fn cursors_must_stay_on_the_api_host() {
        let c = ApiClient::new(client().unwrap(), "https://api.example/", "Bearer t", &[]).unwrap();
        assert_eq!(c.url("/user").unwrap(), "https://api.example/user");
        assert!(c.url("https://api.example/repos?page=2").is_ok());
        assert!(c.url("https://api.example.evil.test/repos?page=2").is_err());
        assert!(c.url("https://evil.test/steal").is_err());
        assert!(ApiClient::new(client().unwrap(), "ftp://x", "Bearer t", &[]).is_err());
        assert!(ApiClient::new(client().unwrap(), "https://x", "Bearer a\nb", &[]).is_err());
    }
}
