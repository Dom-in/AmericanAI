//! The runtime's view of models. Implemented by the application layer on top
//! of the router and gateway; implemented by scripted fakes in tests.

use aai_core::id::AccountId;
use aai_gateway::{CallContext, ChatRequest, ChatResponse};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// One concrete model on one concrete account.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ModelRef {
    pub account_id: AccountId,
    pub model_id: String,
    /// Provider label for people, e.g. "Anthropic".
    pub provider: String,
    /// Known context window in tokens, if any.
    pub context_window: Option<u32>,
}

impl ModelRef {
    pub fn label(&self) -> String {
        format!("{} / {}", self.provider, self.model_id)
    }
}

/// What the run requires of any model that serves it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelNeeds {
    pub tools: bool,
    pub vision: bool,
    /// Label used for model suitability, e.g. "rust_development".
    pub task_kind: Option<String>,
    /// Opaque routing policy supplied by the application (employee/department/task preferences).
    #[serde(default)]
    pub policy: serde_json::Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureKind {
    /// Still failing after the client's own retries with backoff.
    Transient,
    /// Usage limit, exhausted quota, bad credentials: this account is out.
    AccountUnavailable,
    /// This model cannot serve this request (context too long, no tool support...).
    ModelIncompatible,
    /// The request itself is invalid. Another model would not help.
    Fatal,
    /// No model satisfies the requirements right now.
    NoRoute,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, thiserror::Error)]
#[error("{message}")]
pub struct ModelFailure {
    pub kind: FailureKind,
    /// Stable identifier such as "rate_limited" or "quota_exhausted".
    pub code: String,
    pub message: String,
    /// How long the provider asked callers to wait before retrying (a rate
    /// limit's `retry-after`), or until when nothing qualifies, when known.
    #[serde(default)]
    pub retry_after: Option<Duration>,
}

impl ModelFailure {
    pub fn new(kind: FailureKind, code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            kind,
            code: code.into(),
            message: message.into(),
            retry_after: None,
        }
    }

    pub fn with_retry_after(mut self, retry_after: Option<Duration>) -> Self {
        self.retry_after = retry_after;
        self
    }
}

#[async_trait]
pub trait ModelClient: Send + Sync {
    /// Choose the most suitable available model, never one in `exclude`.
    /// Returns `NoRoute` when nothing qualifies.
    async fn select(
        &self,
        needs: &ModelNeeds,
        estimated_tokens: u32,
        exclude: &[ModelRef],
    ) -> Result<ModelRef, ModelFailure>;

    /// Send the request through exactly this model. Implementations retry
    /// transient errors with backoff themselves, so an error returned here
    /// means retrying the same model is not currently worthwhile.
    async fn call(
        &self,
        model: &ModelRef,
        req: &ChatRequest,
        ctx: &CallContext,
    ) -> Result<ChatResponse, ModelFailure>;
}
