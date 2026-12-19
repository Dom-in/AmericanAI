//! Webhook primitives: path tokens, signature verification and the result type.
//!
//! Everything here is pure; `AutomationService::handle_webhook` combines it
//! with storage. The HTTP listener belongs to the application.
//!
//! ## Signature schemes
//!
//! When the workflow's trigger names a secret, a request must carry a valid
//! HMAC-SHA256 signature. Two layouts are accepted:
//!
//! * **Timestamped** (preferred): headers `X-AAI-Timestamp: <unix seconds>` and
//!   `X-AAI-Signature: sha256=<hex>`, where the MAC covers
//!   `"<timestamp>.<body>"`. Requests whose timestamp is further than the
//!   configured tolerance from now are refused.
//! * **GitHub style**: header `X-Hub-Signature-256: sha256=<hex>` (or
//!   `X-AAI-Signature` without a timestamp header), MAC over the raw body.
//!
//! ## Replay protection
//!
//! * A timestamp header, when present, must be fresh — signed or not.
//! * Every accepted signature is remembered; the same signature is refused a
//!   second time. With the timestamped scheme this closes the tolerance
//!   window; with the GitHub scheme it refuses byte-identical redeliveries.
//! * Unsigned requests carrying a delivery id (`X-GitHub-Delivery`,
//!   `X-AAI-Delivery`) are de-duplicated on that id.

use crate::ids::{WorkflowId, WorkflowRunId};
use crate::service::SkipReason;
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;

pub const TIMESTAMP_HEADER: &str = "x-aai-timestamp";
pub const SIGNATURE_HEADER: &str = "x-aai-signature";
pub const GITHUB_SIGNATURE_HEADER: &str = "x-hub-signature-256";
pub const DELIVERY_HEADERS: [&str; 2] = ["x-aai-delivery", "x-github-delivery"];

/// Shortest acceptable path token.
pub const MIN_TOKEN_LEN: usize = 32;

/// Outcome of a webhook request, with the HTTP status the listener should answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum WebhookResult {
    /// A run was queued.
    Accepted {
        workflow_id: WorkflowId,
        run_id: WorkflowRunId,
    },
    /// Authentic, but no run was started (rate cap, already running, emergency stop).
    Skipped {
        workflow_id: WorkflowId,
        reason: SkipReason,
    },
    /// Authentic, but held: a daily model-run cap is reached or the
    /// workflow's pre-check is backing off. Not recorded as delivered.
    Held {
        workflow_id: WorkflowId,
        reason: String,
    },
    /// No enabled webhook workflow has this token.
    NotFound,
    /// Missing or wrong signature, stale timestamp, or the signing secret is unavailable.
    Unauthorized {
        reason: String,
    },
    /// This exact request was already accepted.
    Replayed,
    PayloadTooLarge {
        limit: usize,
    },
}

impl WebhookResult {
    pub fn http_status(&self) -> u16 {
        match self {
            WebhookResult::Accepted { .. } => 202,
            WebhookResult::Skipped {
                reason: SkipReason::RateLimited { .. },
                ..
            } => 429,
            WebhookResult::Skipped {
                reason: SkipReason::EmergencyStop,
                ..
            } => 503,
            WebhookResult::Skipped { .. } => 200,
            WebhookResult::Held { .. } => 429,
            WebhookResult::NotFound => 404,
            WebhookResult::Unauthorized { .. } => 401,
            WebhookResult::Replayed => 409,
            WebhookResult::PayloadTooLarge { .. } => 413,
        }
    }
}

/// A fresh 256-bit token, hex encoded (64 characters).
pub fn generate_token() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)
        .map_err(|e| format!("operating system random source failed: {e}"))?;
    Ok(hex(&bytes))
}

pub fn token_is_well_formed(token: &str) -> bool {
    token.len() >= MIN_TOKEN_LEN
        && token.len() <= 256
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Compare without revealing, through timing, where two strings first differ.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    // The length is not secret (tokens have a fixed, public length).
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    std::hint::black_box(diff) == 0
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(DIGITS[(b >> 4) as usize] as char);
        s.push(DIGITS[(b & 0xf) as usize] as char);
    }
    s
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.is_empty() || !s.len().is_multiple_of(2) {
        return None;
    }
    s.as_bytes()
        .chunks(2)
        .map(|pair| {
            let hi = (*pair.first()? as char).to_digit(16)?;
            let lo = (*pair.get(1)? as char).to_digit(16)?;
            u8::try_from(hi * 16 + lo).ok()
        })
        .collect()
}

/// Compute the signature header value (`sha256=<hex>`) for a request. Useful
/// for senders and tests. `None` only if the MAC cannot be keyed, which HMAC
/// never refuses.
pub fn sign(secret: &str, timestamp: Option<i64>, body: &[u8]) -> Option<String> {
    Some(format!(
        "sha256={}",
        hex(&mac(secret, timestamp, body)?.finalize().into_bytes())
    ))
}

fn mac(secret: &str, timestamp: Option<i64>, body: &[u8]) -> Option<Hmac<Sha256>> {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(secret.as_bytes()).ok()?;
    if let Some(ts) = timestamp {
        mac.update(ts.to_string().as_bytes());
        mac.update(b".");
    }
    mac.update(body);
    Some(mac)
}

/// Verify a `sha256=<hex>` (or bare hex) signature in constant time.
pub fn verify(secret: &str, timestamp: Option<i64>, body: &[u8], signature: &str) -> bool {
    let signature = signature.trim();
    let hex_part = signature.strip_prefix("sha256=").unwrap_or(signature);
    match (unhex(hex_part), mac(secret, timestamp, body)) {
        (Some(bytes), Some(mac)) => mac.verify_slice(&bytes).is_ok(),
        _ => false,
    }
}

/// Case-insensitive header lookup.
pub(crate) fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

/// Headers that may be shown to a workflow: everything except credentials and signatures.
pub(crate) fn safe_headers(
    headers: &[(String, String)],
) -> serde_json::Map<String, serde_json::Value> {
    const HIDDEN: [&str; 6] = [
        "authorization",
        "cookie",
        "signature",
        "token",
        "secret",
        "api-key",
    ];
    headers
        .iter()
        .take(64)
        .map(|(k, v)| (k.to_ascii_lowercase(), v))
        .filter(|(k, v)| !HIDDEN.iter().any(|h| k.contains(h)) && v.len() <= 1024)
        .map(|(k, v)| (k, serde_json::Value::String(v.clone())))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_long_random_and_well_formed() {
        let a = generate_token().unwrap();
        let b = generate_token().unwrap();
        assert_eq!(a.len(), 64);
        assert_ne!(a, b);
        assert!(token_is_well_formed(&a));
        assert!(!token_is_well_formed("short"));
        assert!(!token_is_well_formed(&"a/".repeat(20)));
        assert!(!token_is_well_formed(&"a".repeat(300)));
    }

    #[test]
    fn constant_time_eq_is_correct() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"abcd"));
        assert!(constant_time_eq(b"", b""));
    }

    #[test]
    fn hmac_matches_a_known_vector() {
        // RFC 4231 test case 2.
        let sig = sign("Jefe", None, b"what do ya want for nothing?").unwrap();
        assert_eq!(
            sig,
            "sha256=5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        assert!(verify("Jefe", None, b"what do ya want for nothing?", &sig));
        assert!(verify(
            "Jefe",
            None,
            b"what do ya want for nothing?",
            sig.trim_start_matches("sha256=")
        ));
    }

    #[test]
    fn verification_rejects_anything_altered() {
        let sig = sign("s3cret", Some(1_800_000_000), b"{\"a\":1}").unwrap();
        assert!(verify("s3cret", Some(1_800_000_000), b"{\"a\":1}", &sig));
        assert!(!verify("other", Some(1_800_000_000), b"{\"a\":1}", &sig));
        assert!(!verify("s3cret", Some(1_800_000_001), b"{\"a\":1}", &sig));
        assert!(
            !verify("s3cret", None, b"{\"a\":1}", &sig),
            "dropping the timestamp must not verify"
        );
        assert!(!verify("s3cret", Some(1_800_000_000), b"{\"a\":2}", &sig));
        for garbage in [
            "",
            "sha256=",
            "sha256=zz",
            "sha256=abc",
            "not hex at all",
            "sha256=\u{e9}\u{e9}",
        ] {
            assert!(!verify("s3cret", None, b"x", garbage), "{garbage:?}");
        }
    }

    #[test]
    fn sensitive_headers_are_not_exposed_to_workflows() {
        let headers: Vec<(String, String)> = [
            ("Content-Type", "application/json"),
            ("X-GitHub-Event", "issues"),
            ("Authorization", "Bearer abc"),
            ("Cookie", "sid=1"),
            ("X-Hub-Signature-256", "sha256=00"),
            ("X-Api-Key", "k"),
            ("X-Auth-Token", "t"),
        ]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let safe = safe_headers(&headers);
        let mut names: Vec<&str> = safe.keys().map(String::as_str).collect();
        names.sort_unstable();
        assert_eq!(names, ["content-type", "x-github-event"]);
        assert_eq!(header(&headers, "x-github-event"), Some("issues"));
    }
}
