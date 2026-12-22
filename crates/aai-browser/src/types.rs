//! Shared vocabulary: ids, scopes, configuration.

use crate::ssrf::NetworkPolicy;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;
use std::time::Duration;
use uuid::Uuid;

macro_rules! local_id {
    ($($name:ident),* $(,)?) => {$(
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub Uuid);

        impl $name {
            pub fn new() -> Self { Self(Uuid::now_v7()) }
        }
        impl Default for $name {
            fn default() -> Self { Self::new() }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { self.0.fmt(f) }
        }
        impl FromStr for $name {
            type Err = uuid::Error;
            fn from_str(s: &str) -> Result<Self, Self::Err> { Uuid::parse_str(s).map(Self) }
        }
    )*};
}

local_id!(SessionId, SourceId);

/// Who a piece of research belongs to. Ids are opaque strings owned by other
/// subsystems (organisation); this crate never interprets them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scope {
    pub company_id: Option<String>,
    pub employee_id: Option<String>,
}

impl Scope {
    pub fn company(company_id: impl Into<String>) -> Self {
        Self {
            company_id: Some(company_id.into()),
            employee_id: None,
        }
    }

    pub fn employee(company_id: impl Into<String>, employee_id: impl Into<String>) -> Self {
        Self {
            company_id: Some(company_id.into()),
            employee_id: Some(employee_id.into()),
        }
    }
}

/// Who is asking, for audit records and policy lookup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestContext {
    /// Opaque actor label written to the audit log (e.g. `employee:<id>` or `user`).
    pub actor: String,
    pub scope: Scope,
}

impl RequestContext {
    pub fn new(actor: impl Into<String>, scope: Scope) -> Self {
        Self {
            actor: actor.into(),
            scope,
        }
    }
}

/// Hard limits applied to every fetch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FetchLimits {
    /// Wall-clock limit for the whole fetch, including redirects, robots.txt and rate-limit waits.
    pub total_timeout: Duration,
    pub connect_timeout: Duration,
    /// Maximum body size. Applies to the bytes on the wire and, separately, to the decoded body.
    pub max_body_bytes: u64,
    pub max_redirects: u32,
    /// When false (default) an oversize body is an error. When true the body is
    /// cut at the limit and the document is flagged `truncated`.
    pub truncate_oversize: bool,
}

impl Default for FetchLimits {
    fn default() -> Self {
        Self {
            total_timeout: Duration::from_secs(30),
            connect_timeout: Duration::from_secs(10),
            max_body_bytes: 2 * 1024 * 1024,
            max_redirects: 5,
            truncate_oversize: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RateConfig {
    /// Minimum spacing between request starts to one host.
    pub min_interval_per_host: Duration,
    pub max_concurrent_per_host: usize,
    pub max_concurrent_total: usize,
}

impl Default for RateConfig {
    fn default() -> Self {
        Self {
            min_interval_per_host: Duration::from_millis(1000),
            max_concurrent_per_host: 2,
            max_concurrent_total: 8,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheConfig {
    pub enabled: bool,
    /// How long a stored response is served without contacting the origin.
    pub ttl: Duration,
}

impl Default for CacheConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            ttl: Duration::from_secs(15 * 60),
        }
    }
}

/// Whether robots.txt is honoured. The default is to respect it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "mode")]
pub enum RobotsMode {
    #[default]
    Respect,
    /// The user decided to ignore robots.txt. Who and why are written to the
    /// audit record and the document provenance of every affected fetch.
    Ignore {
        authorized_by: String,
        reason: String,
    },
}

pub const DEFAULT_USER_AGENT: &str = concat!(
    "AmericanAI-Research/",
    env!("CARGO_PKG_VERSION"),
    " (automated research agent)"
);
pub const DEFAULT_ROBOTS_TOKEN: &str = "AmericanAI-Research";
/// The token used before the app was renamed to RivoBot in 0.1.5. Sites may still name it in
/// robots.txt, so with the default token a path must be allowed for this one too.
pub const LEGACY_ROBOTS_TOKEN: &str = "AmericanAI-Research"; // rebrand:keep: sites' robots.txt

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserConfig {
    /// Sent as `User-Agent`. Must identify an automated agent honestly; it must
    /// not imitate a browser and must not contain user identifiers.
    pub user_agent: String,
    /// Product token matched against `User-agent:` lines in robots.txt.
    pub robots_token: String,
    pub robots: RobotsMode,
    pub robots_cache_ttl: Duration,
    pub limits: FetchLimits,
    pub network: NetworkPolicy,
    pub rate: RateConfig,
    pub cache: CacheConfig,
    /// Media types (lower case, no parameters) a response may have. A type
    /// ending in `+json` is accepted when `application/json` is listed.
    pub allowed_content_types: Vec<String>,
}

impl Default for BrowserConfig {
    fn default() -> Self {
        Self {
            user_agent: DEFAULT_USER_AGENT.to_string(),
            robots_token: DEFAULT_ROBOTS_TOKEN.to_string(),
            robots: RobotsMode::Respect,
            robots_cache_ttl: Duration::from_secs(60 * 60),
            limits: FetchLimits::default(),
            network: NetworkPolicy::default(),
            rate: RateConfig::default(),
            cache: CacheConfig::default(),
            allowed_content_types: [
                "text/html",
                "application/xhtml+xml",
                "text/plain",
                "text/markdown",
                "text/csv",
                "application/json",
                "application/xml",
                "text/xml",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect(),
        }
    }
}

impl BrowserConfig {
    /// Reject configurations that would make the agent dishonest about what it is.
    pub fn validate(&self) -> Result<(), crate::BrowserError> {
        let ua = self.user_agent.trim();
        if ua.is_empty() || !ua.is_ascii() || ua.chars().any(|c| c.is_ascii_control()) {
            return Err(crate::BrowserError::Invalid(
                "user agent must be non-empty printable ASCII".into(),
            ));
        }
        let lower = ua.to_ascii_lowercase();
        for marker in [
            "mozilla/",
            "chrome/",
            "safari/",
            "firefox/",
            "edg/",
            "applewebkit",
            "gecko/",
            "opera/",
            "msie",
            "trident/",
        ] {
            if lower.contains(marker) {
                return Err(crate::BrowserError::Invalid(format!(
                    "user agent must not imitate a browser (contains {marker:?})"
                )));
            }
        }
        if ua.contains('@') {
            return Err(crate::BrowserError::Invalid(
                "user agent must not contain an email address or user identifier".into(),
            ));
        }
        let tok = self.robots_token.trim();
        if tok.is_empty()
            || !tok
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err(crate::BrowserError::Invalid(
                "robots token must be letters, digits, '-' or '_'".into(),
            ));
        }
        if self.limits.max_body_bytes == 0 {
            return Err(crate::BrowserError::Invalid(
                "max_body_bytes must be greater than zero".into(),
            ));
        }
        if self.rate.max_concurrent_per_host == 0 || self.rate.max_concurrent_total == 0 {
            return Err(crate::BrowserError::Invalid(
                "concurrency caps must be greater than zero".into(),
            ));
        }
        Ok(())
    }
}

/// SHA-256 of `bytes` as lower-case hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest.iter() {
        out.push(HEX[usize::from(b >> 4)] as char);
        out.push(HEX[usize::from(b & 0x0f)] as char);
    }
    out
}

/// Current UTC time truncated to microseconds, the precision timestamps are
/// stored with, so a value returned to a caller equals the one read back later.
pub(crate) fn now() -> chrono::DateTime<chrono::Utc> {
    use chrono::SubsecRound;
    aai_core::now().trunc_subsecs(6)
}
