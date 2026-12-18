use std::time::Duration;
use thiserror::Error;

/// Provider failure, classified so the router can react correctly.
#[derive(Debug, Clone, Error, PartialEq)]
pub enum ProviderError {
    #[error("rate limited{}", retry_after.map(|d| format!(" (retry after {}s)", d.as_secs())).unwrap_or_default())]
    RateLimited { retry_after: Option<Duration> },
    #[error("quota or credit exhausted: {0}")]
    QuotaExhausted(String),
    #[error("authentication failed: {0}")]
    Auth(String),
    #[error("model not found: {0}")]
    ModelNotFound(String),
    #[error("context too long: {0}")]
    ContextTooLong(String),
    #[error("invalid request: {0}")]
    InvalidRequest(String),
    #[error("provider overloaded or server error ({status}): {message}")]
    Server { status: u16, message: String },
    #[error("network error: {0}")]
    Network(String),
    #[error("timed out")]
    Timeout,
    #[error("not supported by this provider: {0}")]
    Unsupported(String),
    #[error("missing credential: {0}")]
    MissingCredential(String),
    #[error("unexpected response: {0}")]
    Decode(String),
}

/// How the router should treat a failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureClass {
    /// Retry the same account after backoff (network blips, 5xx, 429).
    Transient,
    /// This account cannot serve requests for a while: move to another account.
    AccountUnavailable,
    /// This model cannot serve this request; another model might.
    ModelIncompatible,
    /// The request itself is bad; switching will not help.
    Fatal,
}

impl ProviderError {
    pub fn class(&self) -> FailureClass {
        use FailureClass::*;
        match self {
            Self::RateLimited { .. } | Self::Server { .. } | Self::Network(_) | Self::Timeout => {
                Transient
            }
            Self::QuotaExhausted(_) | Self::Auth(_) | Self::MissingCredential(_) => {
                AccountUnavailable
            }
            Self::ModelNotFound(_) | Self::ContextTooLong(_) | Self::Unsupported(_) => {
                ModelIncompatible
            }
            Self::InvalidRequest(_) | Self::Decode(_) => Fatal,
        }
    }

    /// Short stable identifier stored in usage records.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::RateLimited { .. } => "rate_limited",
            Self::QuotaExhausted(_) => "quota_exhausted",
            Self::Auth(_) => "auth",
            Self::ModelNotFound(_) => "model_not_found",
            Self::ContextTooLong(_) => "context_too_long",
            Self::InvalidRequest(_) => "invalid_request",
            Self::Server { .. } => "server",
            Self::Network(_) => "network",
            Self::Timeout => "timeout",
            Self::Unsupported(_) => "unsupported",
            Self::MissingCredential(_) => "missing_credential",
            Self::Decode(_) => "decode",
        }
    }

    pub fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::RateLimited { retry_after } => *retry_after,
            _ => None,
        }
    }

    /// Classify an HTTP error response. Body text is used to separate quota
    /// exhaustion and context-length errors from generic 4xx responses.
    pub fn from_http(status: u16, body: &str, retry_after: Option<Duration>) -> Self {
        let lower = body.to_ascii_lowercase();
        let msg = truncate(body, 400);
        let mentions = |needles: &[&str]| needles.iter().any(|n| lower.contains(n));
        match status {
            401 | 403 => Self::Auth(msg),
            402 => Self::QuotaExhausted(msg),
            404 => Self::ModelNotFound(msg),
            408 => Self::Timeout,
            413 => Self::ContextTooLong(msg),
            429 if mentions(&["insufficient_quota", "quota", "credit", "billing"]) => {
                Self::QuotaExhausted(msg)
            }
            429 => Self::RateLimited { retry_after },
            400 | 422
                if mentions(&[
                    "context length",
                    "context_length",
                    "too many tokens",
                    "prompt is too long",
                    "maximum context",
                ]) =>
            {
                Self::ContextTooLong(msg)
            }
            400 | 422 if mentions(&["credit balance", "insufficient_quota"]) => {
                Self::QuotaExhausted(msg)
            }
            400..=499 => Self::InvalidRequest(msg),
            529 => Self::RateLimited { retry_after }, // Anthropic "overloaded"
            _ => Self::Server {
                status,
                message: msg,
            },
        }
    }
}

impl From<reqwest::Error> for ProviderError {
    fn from(e: reqwest::Error) -> Self {
        if e.is_timeout() {
            Self::Timeout
        } else if e.is_decode() {
            Self::Decode(e.to_string())
        } else {
            Self::Network(e.to_string())
        }
    }
}

pub(crate) fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &s[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_http_errors() {
        assert_eq!(
            ProviderError::from_http(429, "slow down", None).class(),
            FailureClass::Transient
        );
        assert_eq!(
            ProviderError::from_http(429, r#"{"error":{"code":"insufficient_quota"}}"#, None)
                .class(),
            FailureClass::AccountUnavailable
        );
        assert_eq!(
            ProviderError::from_http(401, "bad key", None).class(),
            FailureClass::AccountUnavailable
        );
        assert_eq!(
            ProviderError::from_http(
                400,
                "This model's maximum context length is 8192 tokens",
                None
            )
            .class(),
            FailureClass::ModelIncompatible
        );
        assert_eq!(
            ProviderError::from_http(400, "bad field", None).class(),
            FailureClass::Fatal
        );
        assert_eq!(
            ProviderError::from_http(503, "", None).class(),
            FailureClass::Transient
        );
    }

    #[test]
    fn truncate_respects_char_boundaries() {
        let s = "ééééé";
        assert!(truncate(s, 3).starts_with('é'));
    }
}
