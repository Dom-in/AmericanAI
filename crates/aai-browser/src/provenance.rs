//! Where a piece of web content came from, and which policy decisions applied.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use url::Url;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedirectHop {
    pub from: String,
    pub to: String,
    pub status: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CacheStatus {
    /// Fetched from the origin.
    Miss,
    /// Served from the cache within its TTL; the origin was not contacted.
    Hit,
    /// The TTL had passed; the origin confirmed the stored copy with `304 Not Modified`.
    Revalidated,
    /// The cache was disabled or bypassed for this request.
    Bypassed,
}

/// How robots.txt applied to a fetch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "outcome")]
pub enum RobotsOutcome {
    /// robots.txt was consulted for every hop and permitted the fetch.
    Allowed,
    /// robots.txt was not consulted because the user overrode it.
    Overridden {
        authorized_by: String,
        reason: String,
    },
    /// No request was made (cache hit), so robots.txt was not consulted again.
    NotConsulted,
}

/// Provenance carried by every [`crate::WebDocument`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Provenance {
    pub requested_url: String,
    pub final_url: String,
    pub redirect_chain: Vec<RedirectHop>,
    /// When the body was received from the origin (for cache hits: the original fetch).
    pub fetched_at: DateTime<Utc>,
    pub status: u16,
    /// SHA-256 (lower-case hex) of the decoded body bytes.
    pub content_hash: String,
    /// Media type without parameters, lower case.
    pub content_type: String,
    pub charset: Option<String>,
    pub cache: CacheStatus,
    pub cache_hit: bool,
    /// The body was cut at the size limit.
    pub truncated: bool,
    pub bytes: u64,
    pub robots: RobotsOutcome,
}

/// One recorded policy decision, for the audit trail.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyDecision {
    /// `url`, `ssrf`, `domain_rules`, `robots`, `cache`, `rate_limit`, `redirect`, `content_type`, `limits`, `budget`.
    pub check: String,
    /// `allowed`, `blocked`, `overridden`, `hit`, `miss`, `revalidated`, `waited`, ...
    pub outcome: String,
    pub detail: String,
}

impl PolicyDecision {
    pub fn new(check: &str, outcome: &str, detail: impl Into<String>) -> Self {
        Self {
            check: check.to_string(),
            outcome: outcome.to_string(),
            detail: detail.into(),
        }
    }
}

const TRACKING_PARAMS: [&str; 9] = [
    "fbclid", "gclid", "dclid", "msclkid", "mc_cid", "mc_eid", "igshid", "yclid", "_hsenc",
];

/// Canonical form of a URL for de-duplication and cache keys: no fragment, no
/// tracking parameters (`utm_*` and well-known click ids), no empty query.
/// Scheme and host case and default ports are already normalised by the parser.
pub fn canonical_url(url: &Url) -> String {
    let mut u = url.clone();
    u.set_fragment(None);
    if u.query().is_some() {
        let kept: Vec<(String, String)> = u
            .query_pairs()
            .filter(|(k, _)| {
                let k = k.to_ascii_lowercase();
                !(k.starts_with("utm_") || TRACKING_PARAMS.contains(&k.as_str()))
            })
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        if kept.is_empty() {
            u.set_query(None);
        } else if kept.len() != url.query_pairs().count() {
            u.query_pairs_mut().clear().extend_pairs(kept);
        }
    }
    u.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(s: &str) -> String {
        canonical_url(&Url::parse(s).unwrap())
    }

    #[test]
    fn canonical_urls_drop_fragments_tracking_and_default_ports() {
        assert_eq!(
            c("HTTPS://Example.COM:443/a#section"),
            "https://example.com/a"
        );
        assert_eq!(
            c("https://example.com/a?utm_source=x&utm_medium=y"),
            "https://example.com/a"
        );
        assert_eq!(
            c("https://example.com/a?id=7&utm_source=x&fbclid=abc"),
            "https://example.com/a?id=7"
        );
        assert_eq!(c("https://example.com/a?"), "https://example.com/a");
        assert_eq!(c("https://example.com"), "https://example.com/");
        // Untouched queries keep their exact encoding and order.
        assert_eq!(
            c("https://example.com/s?q=a+b&z=1&a=2"),
            "https://example.com/s?q=a+b&z=1&a=2"
        );
    }
}
