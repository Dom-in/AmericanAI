//! Provider failures and their classification.
//!
//! `ProviderError::from_http` (in `error/generic.rs`) holds the generic rules.
//! Provider-specific rules live in `profiles/<slug>.rs`; [`classify`] asks the
//! account's profile first and falls back to the generic rules.

mod generic;

use crate::catalog::ProviderKind;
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

/// Start of the message of a [`ProviderError::Network`] raised because nothing
/// answers on a loopback address: a local model server that is switched off.
/// Waiting and retrying will not start it, so the class is AccountUnavailable
/// (GW-15) and the gateway re-checks the port before using the account again.
pub const LOCAL_SERVER_DOWN: &str = "local server is not running";

/// Start of the message of a [`ProviderError::Network`] raised because a
/// paired device cannot be used right now. Like [`LOCAL_SERVER_DOWN`]:
/// retrying does not help, another account does.
pub const DEVICE_OFFLINE: &str = "paired computer is not available";

/// Start of the message of a [`ProviderError::Unsupported`] raised because the
/// model cannot use tools (a local server says so when tools are sent to it).
/// Another model may serve; this one never will.
pub const NO_TOOL_SUPPORT: &str = "the model cannot use tools";

/// Start of the message of a [`ProviderError::Unsupported`] raised because the
/// server could not read a tool call the model wrote (a small local model
/// writing broken JSON or XML). It says nothing about the account's health,
/// so it is not `Transient`; the same model may write it right when asked again.
pub const TOOL_CALL_UNREADABLE: &str = "the model wrote a tool call that could not be read";

impl ProviderError {
    pub fn device_offline(detail: impl std::fmt::Display) -> Self {
        Self::Network(format!("{DEVICE_OFFLINE}: {detail}"))
    }

    pub fn is_device_offline(&self) -> bool {
        matches!(self, Self::Network(m) if m.starts_with(DEVICE_OFFLINE))
    }

    /// A local model server on a loopback address refused the connection.
    pub fn local_server_down(detail: impl std::fmt::Display) -> Self {
        Self::Network(format!("{LOCAL_SERVER_DOWN}: {detail}"))
    }

    pub fn is_local_server_down(&self) -> bool {
        matches!(self, Self::Network(m) if m.starts_with(LOCAL_SERVER_DOWN))
    }

    pub fn no_tool_support(detail: impl std::fmt::Display) -> Self {
        Self::Unsupported(format!("{NO_TOOL_SUPPORT}: {detail}"))
    }

    pub fn is_no_tool_support(&self) -> bool {
        matches!(self, Self::Unsupported(m) if m.starts_with(NO_TOOL_SUPPORT))
    }

    pub fn tool_call_unreadable(detail: impl std::fmt::Display) -> Self {
        Self::Unsupported(format!("{TOOL_CALL_UNREADABLE}: {detail}"))
    }

    pub fn is_tool_call_unreadable(&self) -> bool {
        matches!(self, Self::Unsupported(m) if m.starts_with(TOOL_CALL_UNREADABLE))
    }

    pub fn class(&self) -> FailureClass {
        use FailureClass::*;
        match self {
            e if e.is_local_server_down() || e.is_device_offline() => AccountUnavailable,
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

    /// [`Self::kind`], or a finer identifier where the message says more:
    /// `no_tool_support` and `tool_call_unreadable` (both of kind `unsupported`).
    /// For the runtime's failure codes; usage records keep [`Self::kind`].
    pub fn code(&self) -> &'static str {
        if self.is_no_tool_support() {
            "no_tool_support"
        } else if self.is_tool_call_unreadable() {
            "tool_call_unreadable"
        } else {
            self.kind()
        }
    }

    pub fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::RateLimited { retry_after } => *retry_after,
            _ => None,
        }
    }
}

/// Classify an HTTP error for an account of `kind`: the provider's profile
/// first, then the generic rules. `None` (no known kind) uses only the generic rules.
pub fn classify(
    kind: Option<ProviderKind>,
    status: u16,
    body: &str,
    retry_after: Option<Duration>,
) -> ProviderError {
    kind.and_then(crate::profiles::profile_for)
        .and_then(|p| (p.classify)(status, body, retry_after))
        .unwrap_or_else(|| ProviderError::from_http(status, body, retry_after))
}

/// Classify an error object found inside a 200 response or a stream chunk
/// (GW-5). The HTTP-like status comes from `error.code` or `error.status`
/// when it is one; otherwise 500.
pub fn classify_body_error(kind: Option<ProviderKind>, err: &serde_json::Value) -> ProviderError {
    let status = ["code", "status"]
        .iter()
        .find_map(|k| err[*k].as_u64().or_else(|| err[*k].as_str()?.parse().ok()))
        .filter(|c| (400..=599).contains(c))
        .map_or(500, |c| c as u16);
    classify(kind, status, &err.to_string(), None)
}

/// MiniMax style `base_resp` (GW-12): a non-zero `status_code` is a failure,
/// even inside an HTTP 200. Returns the classified error, if any.
pub fn base_resp_error(kind: Option<ProviderKind>, v: &serde_json::Value) -> Option<ProviderError> {
    let code = v["base_resp"]["status_code"].as_i64()?;
    (code != 0).then(|| classify(kind, 500, &v.to_string(), None))
}

impl From<reqwest::Error> for ProviderError {
    fn from(e: reqwest::Error) -> Self {
        if e.is_timeout() {
            Self::Timeout
        } else if e.is_decode() {
            Self::Decode(e.to_string())
        } else if e.is_connect() && e.url().is_some_and(is_loopback) {
            Self::local_server_down(e)
        } else {
            Self::Network(e.to_string())
        }
    }
}

/// Whether a URL points at this machine.
pub fn is_loopback(url: &reqwest::Url) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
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
