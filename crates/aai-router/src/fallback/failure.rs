//! Router-side failure kinds.
//!
//! The gateway's [`FailureClass`] has four coarse classes. Failover needs a
//! finer split (a usage limit and rejected credentials are both
//! "account unavailable" but are treated very differently), so this module
//! maps each [`ProviderError`] to a [`FailureKind`] without changing the
//! gateway. Every kind maps back to exactly one gateway class.

use aai_gateway::{FailureClass, ProviderError};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::time::Duration;

/// What went wrong, as far as choosing the next option is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureKind {
    /// 429: wait for `retry_after`, try another account meanwhile.
    RateLimited,
    /// Credits exhausted or a usage limit reached: long rest for the account,
    /// until the owner acts or the provider's window resets.
    UsageLimit,
    /// Credentials rejected or missing: never retried until the owner acts.
    Auth,
    /// 5xx: exponential back-off with jitter.
    Outage,
    /// Connection failure or timeout: short back-off.
    Network,
    /// Nothing answers on a local model server's port: it is switched off.
    /// Retrying will not start it; the account rests and other options serve.
    LocalServerDown,
    /// The model is not offered (404) or cannot do what was asked: skip it.
    ModelUnavailable,
    /// The conversation is too long for this model: another model may fit it.
    ContextTooLong,
    /// The request itself is invalid (or the answer unreadable, which the
    /// gateway also treats as fatal): no other option would help.
    InvalidRequest,
}

impl FailureKind {
    pub const ALL: [FailureKind; 9] = [
        Self::RateLimited,
        Self::UsageLimit,
        Self::Auth,
        Self::Outage,
        Self::Network,
        Self::LocalServerDown,
        Self::ModelUnavailable,
        Self::ContextTooLong,
        Self::InvalidRequest,
    ];

    pub fn of(error: &ProviderError) -> Self {
        match error {
            e if e.is_local_server_down() => Self::LocalServerDown,
            ProviderError::RateLimited { .. } => Self::RateLimited,
            ProviderError::QuotaExhausted(_) => Self::UsageLimit,
            ProviderError::Auth(_) | ProviderError::MissingCredential(_) => Self::Auth,
            ProviderError::Server { .. } => Self::Outage,
            ProviderError::Network(_) | ProviderError::Timeout => Self::Network,
            ProviderError::ModelNotFound(_) | ProviderError::Unsupported(_) => {
                Self::ModelUnavailable
            }
            ProviderError::ContextTooLong(_) => Self::ContextTooLong,
            // The gateway treats an unreadable answer as fatal: no retry, no fallback.
            ProviderError::InvalidRequest(_) | ProviderError::Decode(_) => Self::InvalidRequest,
        }
    }

    /// The gateway's coarse class for this kind.
    pub fn class(self) -> FailureClass {
        match self {
            Self::RateLimited | Self::Outage | Self::Network => FailureClass::Transient,
            Self::UsageLimit | Self::Auth | Self::LocalServerDown => {
                FailureClass::AccountUnavailable
            }
            Self::ModelUnavailable | Self::ContextTooLong => FailureClass::ModelIncompatible,
            Self::InvalidRequest => FailureClass::Fatal,
        }
    }

    /// Stable identifier, stored in breakers and shown in events.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RateLimited => "rate_limited",
            Self::UsageLimit => "usage_limit",
            Self::Auth => "auth",
            Self::Outage => "outage",
            Self::Network => "network",
            Self::LocalServerDown => "local_server_down",
            Self::ModelUnavailable => "model_unavailable",
            Self::ContextTooLong => "context_too_long",
            Self::InvalidRequest => "invalid_request",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }

    /// Whether this failure says the account (not the request) is the problem,
    /// so another account of the same provider should serve the same model next.
    pub fn rotates_account(self) -> bool {
        matches!(
            self,
            Self::RateLimited
                | Self::UsageLimit
                | Self::Auth
                | Self::Outage
                | Self::Network
                | Self::LocalServerDown
        )
    }
}

impl fmt::Display for FailureKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::RateLimited => "rate limit",
            Self::UsageLimit => "credits or usage limit",
            Self::Auth => "rejected credentials",
            Self::Outage => "provider outage",
            Self::Network => "network failure",
            Self::LocalServerDown => "local model server not running",
            Self::ModelUnavailable => "model unavailable",
            Self::ContextTooLong => "conversation too long for the model",
            Self::InvalidRequest => "invalid request",
        })
    }
}

/// A failed provider call. Build it from a [`ProviderError`] with `From`, or
/// with [`FailureReport::new`] when the caller has its own error type.
#[derive(Debug, Clone, PartialEq)]
pub struct FailureReport {
    pub kind: FailureKind,
    pub message: String,
    /// The provider's requested wait, if it gave one.
    pub retry_after: Option<Duration>,
}

impl FailureReport {
    pub fn new(kind: FailureKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            retry_after: None,
        }
    }

    pub fn with_retry_after(mut self, retry_after: Option<Duration>) -> Self {
        self.retry_after = retry_after;
        self
    }
}

impl From<&ProviderError> for FailureReport {
    fn from(e: &ProviderError) -> Self {
        Self {
            kind: FailureKind::of(e),
            message: e.to_string(),
            retry_after: e.retry_after(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_provider_error_maps_to_a_kind_consistent_with_the_gateway_class() {
        let errors = [
            ProviderError::RateLimited { retry_after: None },
            ProviderError::QuotaExhausted("x".into()),
            ProviderError::Auth("x".into()),
            ProviderError::MissingCredential("x".into()),
            ProviderError::Server {
                status: 503,
                message: "x".into(),
            },
            ProviderError::Decode("x".into()),
            ProviderError::Network("x".into()),
            ProviderError::Timeout,
            ProviderError::ModelNotFound("x".into()),
            ProviderError::Unsupported("x".into()),
            ProviderError::ContextTooLong("x".into()),
            ProviderError::InvalidRequest("x".into()),
            ProviderError::local_server_down("connection refused"),
        ];
        for e in &errors {
            assert_eq!(FailureKind::of(e).class(), e.class(), "{e:?}");
        }
        assert_eq!(FailureKind::of(&errors[1]), FailureKind::UsageLimit);
        assert_eq!(FailureKind::of(&errors[3]), FailureKind::Auth);
        assert_eq!(FailureKind::of(&errors[7]), FailureKind::Network);
        assert_eq!(FailureKind::of(&errors[12]), FailureKind::LocalServerDown);
    }

    #[test]
    fn identifiers_round_trip_and_match_serde() {
        for k in FailureKind::ALL {
            assert_eq!(FailureKind::parse(k.as_str()), Some(k));
            assert_eq!(serde_json::to_value(k).unwrap(), k.as_str());
            assert!(!k.to_string().is_empty());
        }
        assert_eq!(FailureKind::parse("nope"), None);
    }

    #[test]
    fn only_account_problems_rotate_accounts() {
        assert!(FailureKind::RateLimited.rotates_account());
        assert!(FailureKind::Auth.rotates_account());
        assert!(!FailureKind::ModelUnavailable.rotates_account());
        assert!(!FailureKind::ContextTooLong.rotates_account());
        assert!(!FailureKind::InvalidRequest.rotates_account());
    }

    #[test]
    fn report_keeps_the_retry_after() {
        let r = FailureReport::from(&ProviderError::RateLimited {
            retry_after: Some(Duration::from_secs(42)),
        });
        assert_eq!(r.kind, FailureKind::RateLimited);
        assert_eq!(r.retry_after, Some(Duration::from_secs(42)));
        let manual = FailureReport::new(FailureKind::Outage, "down")
            .with_retry_after(Some(Duration::from_secs(1)));
        assert_eq!(manual.retry_after, Some(Duration::from_secs(1)));
    }
}
