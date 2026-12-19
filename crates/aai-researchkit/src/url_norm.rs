//! URL normalisation and content hashing, the two keys sources are
//! deduplicated by.
//!
//! Two URLs name the same source when they differ only in letter case of the
//! scheme or host, a default port, credentials, the fragment, or tracking
//! parameters (`utm_*`, `fbclid`, `gclid`, ...). Everything else, including
//! the order of the remaining query parameters and the path's letter case, is
//! kept: servers may treat those as different resources.

use crate::error::ResearchError;
use sha2::{Digest, Sha256};
use url::Url;

/// Longest URL accepted, in bytes.
pub const MAX_URL_BYTES: usize = 4096;

/// Query parameters that only track the visitor. Compared case-insensitively.
const TRACKING_PARAMS: &[&str] = &[
    "fbclid",
    "gclid",
    "gclsrc",
    "dclid",
    "gbraid",
    "wbraid",
    "msclkid",
    "yclid",
    "twclid",
    "ttclid",
    "igshid",
    "li_fat_id",
    "mc_cid",
    "mc_eid",
    "_ga",
    "_gl",
    "_hsenc",
    "_hsmi",
    "__hstc",
    "__hssc",
    "__hsfp",
    "hsctatracking",
    "mkt_tok",
    "oly_anon_id",
    "oly_enc_id",
    "vero_id",
    "ref_src",
    "ref_url",
];

/// Prefixes of tracking parameter names (`utm_source`, `utm_medium`, ...).
const TRACKING_PREFIXES: &[&str] = &["utm_", "pk_", "mtm_"];

fn is_tracking(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    TRACKING_PARAMS.contains(&lower.as_str())
        || TRACKING_PREFIXES.iter().any(|p| lower.starts_with(p))
}

/// The canonical form of an absolute http(s) URL: lower-case scheme and host,
/// no default port, no credentials, no fragment, no tracking parameters, and
/// no empty query. Other schemes are refused.
pub fn normalise_url(input: &str) -> Result<String, ResearchError> {
    let trimmed = input.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_URL_BYTES {
        return Err(ResearchError::invalid(format!(
            "a source URL must be 1 to {MAX_URL_BYTES} bytes"
        )));
    }
    let mut url = Url::parse(trimmed)
        .map_err(|e| ResearchError::invalid(format!("not an absolute URL ({e}): {trimmed:?}")))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(ResearchError::invalid(format!(
            "only http and https sources can be recorded, not {:?}",
            url.scheme()
        )));
    }
    if url.host_str().is_none_or(str::is_empty) {
        return Err(ResearchError::invalid("a source URL needs a host"));
    }
    // The url crate already lower-cases the scheme and a domain host and drops
    // a default port. Credentials never belong in a citation.
    let _ = url.set_username("");
    let _ = url.set_password(None);
    url.set_fragment(None);
    let total = url.query_pairs().count();
    let kept: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(k, _)| !is_tracking(k))
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    if kept.is_empty() {
        url.set_query(None);
    } else if kept.len() != total {
        // Re-encode only when something was removed, so an untouched query
        // keeps its exact spelling.
        url.query_pairs_mut().clear().extend_pairs(kept);
    }
    Ok(url.to_string())
}

/// SHA-256 (lower-case hex) of `content` with whitespace runs collapsed and
/// the ends trimmed, so the same page text hashes the same whatever its
/// line wrapping.
pub fn content_hash(content: &str) -> String {
    let normalised = content.split_whitespace().collect::<Vec<_>>().join(" ");
    hex(&Sha256::digest(normalised.as_bytes()))
}

/// Whether `s` is a lower-case SHA-256 hex digest.
pub fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(DIGITS[(b >> 4) as usize] as char);
        out.push(DIGITS[(b & 0x0f) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_ignores_layout_only() {
        assert_eq!(content_hash("a  b\n c "), content_hash("a b c"));
        assert_ne!(content_hash("a b c"), content_hash("a b d"));
        assert!(is_sha256_hex(&content_hash("x")));
        assert_eq!(
            content_hash(""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn sha_hex_check() {
        assert!(!is_sha256_hex("ABC"));
        assert!(!is_sha256_hex(&"A".repeat(64)));
        assert!(is_sha256_hex(&"a".repeat(64)));
    }
}
