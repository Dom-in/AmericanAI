//! Error type for the web research layer.

use crate::ssrf::BlockReason;
use aai_core::CoreError;
use aai_storage::StorageError;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Which part of a research session budget ran out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BudgetKind {
    Pages,
    Bytes,
    Time,
}

#[derive(Debug, Error)]
pub enum BrowserError {
    #[error("invalid url {url:?}: {message}")]
    InvalidUrl { url: String, message: String },

    /// Refused by the network (SSRF) policy before or after DNS resolution.
    #[error("blocked by network policy: {url}: {reason}")]
    Blocked { url: String, reason: BlockReason },

    #[error("domain {host} is not permitted for this scope: {detail}")]
    DomainDenied { host: String, detail: String },

    #[error("robots.txt does not permit fetching {url}: {detail}")]
    RobotsDisallowed { url: String, detail: String },

    #[error("timed out after {after_ms} ms fetching {url}")]
    Timeout { url: String, after_ms: u64 },

    #[error("response body exceeds the limit of {limit} bytes")]
    BodyTooLarge { limit: u64 },

    #[error("decompressed body exceeds the limit of {limit} bytes")]
    DecompressionLimit { limit: u64 },

    #[error("more than {max} redirects")]
    TooManyRedirects { max: u32 },

    #[error("redirect loop at {url}")]
    RedirectLoop { url: String },

    #[error("content type {content_type:?} is not on the allowlist")]
    ContentTypeNotAllowed { content_type: String },

    #[error("unsupported content encoding {0:?}")]
    UnsupportedEncoding(String),

    #[error("http status {status} from {url}")]
    HttpStatus { status: u16, url: String },

    #[error("dns resolution failed for {host}: {message}")]
    Dns { host: String, message: String },

    #[error("network error: {0}")]
    Network(String),

    #[error("could not extract content: {0}")]
    Extract(String),

    #[error("no search provider configured")]
    NoSearchProvider,

    #[error("search provider {provider}: {message}")]
    SearchProvider { provider: String, message: String },

    #[error("secret {reference:?} is not available")]
    MissingSecret { reference: String },

    #[error("research session budget exceeded: {kind:?} (limit {limit})")]
    BudgetExceeded { kind: BudgetKind, limit: u64 },

    #[error("research session not found: {0}")]
    SessionNotFound(String),

    #[error("research session {0} is closed")]
    SessionClosed(String),

    #[error("invalid input: {0}")]
    Invalid(String),

    #[error(transparent)]
    Storage(#[from] StorageError),
}

impl From<sqlx::Error> for BrowserError {
    fn from(e: sqlx::Error) -> Self {
        Self::Storage(StorageError::Sqlx(e))
    }
}

impl From<serde_json::Error> for BrowserError {
    fn from(e: serde_json::Error) -> Self {
        Self::Storage(StorageError::Json(e))
    }
}

impl BrowserError {
    /// True when the request was refused by policy rather than failing.
    pub fn is_policy_block(&self) -> bool {
        matches!(
            self,
            Self::Blocked { .. } | Self::DomainDenied { .. } | Self::RobotsDisallowed { .. }
        )
    }
}

impl From<BrowserError> for CoreError {
    fn from(e: BrowserError) -> Self {
        let msg = e.to_string();
        match e {
            BrowserError::InvalidUrl { .. }
            | BrowserError::Invalid(_)
            | BrowserError::Extract(_) => CoreError::Invalid(msg),
            BrowserError::Blocked { .. }
            | BrowserError::DomainDenied { .. }
            | BrowserError::RobotsDisallowed { .. }
            | BrowserError::BudgetExceeded { .. } => CoreError::PermissionDenied(msg),
            BrowserError::SessionNotFound(id) => CoreError::NotFound {
                entity: "research session",
                id,
            },
            BrowserError::SessionClosed(_) => CoreError::Conflict(msg),
            BrowserError::Storage(s) => s.into(),
            BrowserError::Timeout { .. }
            | BrowserError::BodyTooLarge { .. }
            | BrowserError::DecompressionLimit { .. }
            | BrowserError::TooManyRedirects { .. }
            | BrowserError::RedirectLoop { .. }
            | BrowserError::ContentTypeNotAllowed { .. }
            | BrowserError::UnsupportedEncoding(_)
            | BrowserError::HttpStatus { .. }
            | BrowserError::Dns { .. }
            | BrowserError::Network(_)
            | BrowserError::NoSearchProvider
            | BrowserError::SearchProvider { .. }
            | BrowserError::MissingSecret { .. } => CoreError::Provider(msg),
        }
    }
}

pub type BrowserResult<T> = Result<T, BrowserError>;
