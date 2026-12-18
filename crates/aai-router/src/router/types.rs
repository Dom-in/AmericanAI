//! Public configuration and result types of the router service.

use crate::fallback::BreakerConfig;
use crate::request::{ModelRef, Requirements};
use crate::selection::{Candidate, Exclusion, SelectionConfig};
use aai_core::id::AccountId;
use aai_gateway::{ChatResponse, EventStream};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Limits and tunables for execution.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RouterConfig {
    /// Hard cap on provider calls for one routed request, across all
    /// candidates and retries.
    pub max_attempts: u32,
    /// Retries of the *same* candidate after a transient failure.
    pub max_retries_per_candidate: u32,
    /// First backoff; doubles on each retry of the same candidate.
    pub base_backoff: Duration,
    pub max_backoff: Duration,
    /// Random extra wait as a fraction of the backoff (0.2 = up to +20%).
    /// Set to 0 for a deterministic schedule.
    pub jitter: f64,
    /// A provider-requested `retry_after` up to this long is waited out on the
    /// same candidate; anything longer moves on to the next candidate at once.
    pub max_retry_after: Duration,
    /// Overall time budget for one routed request. Checked before every
    /// attempt and before every wait; a call already in flight is not cut off.
    pub deadline: Duration,
    /// When a provider reports the context as too long, the conversation is
    /// trimmed to this fraction of its estimated size (or the model's known
    /// window, whichever is smaller) and retried once.
    pub context_shrink_factor: f64,
    pub selection: SelectionConfig,
    /// Circuit breakers per model, account and provider (see [`crate::fallback`]).
    #[serde(default)]
    pub breaker: BreakerConfig,
}

impl Default for RouterConfig {
    fn default() -> Self {
        Self {
            max_attempts: 8,
            max_retries_per_candidate: 2,
            base_backoff: Duration::from_millis(500),
            max_backoff: Duration::from_secs(8),
            jitter: 0.2,
            max_retry_after: Duration::from_secs(10),
            deadline: Duration::from_secs(120),
            context_shrink_factor: 0.75,
            selection: SelectionConfig::default(),
            breaker: BreakerConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttemptOutcome {
    Success,
    /// The provider call was made and failed.
    Failed,
    /// No call was made (the conversation could not be fitted to the model).
    Skipped,
}

/// One step of the fallback chain, in the order it happened.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Attempt {
    pub account_id: AccountId,
    pub model_id: String,
    pub outcome: AttemptOutcome,
    /// Stable identifier of the failure (`ProviderError::kind`, or
    /// `"gateway"` / `"context_cannot_fit"`). `None` on success.
    pub error_kind: Option<String>,
    pub error_message: Option<String>,
    /// Wall time of the call. For a stream: time until its first event.
    pub latency_ms: u64,
    /// Messages trimmed from the conversation for this attempt (0 = sent in full).
    pub omitted_messages: usize,
    /// How long the provider asked callers to wait before retrying (a rate
    /// limit's `retry-after`), in milliseconds. `None` when it did not say.
    #[serde(default)]
    pub retry_after_ms: Option<u64>,
}

impl Attempt {
    /// The provider-requested wait before retrying, if any.
    pub fn retry_after(&self) -> Option<Duration> {
        self.retry_after_ms.map(Duration::from_millis)
    }
}

/// A completed chat plus how it was routed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoutedResponse {
    pub response: ChatResponse,
    /// The account and model that produced `response`.
    pub account_id: AccountId,
    pub model_id: String,
    /// Every attempt including the successful last one.
    pub attempts: Vec<Attempt>,
    /// Messages omitted by context fitting in the request that succeeded.
    pub omitted_messages: usize,
}

/// A started stream plus how it was routed. See the module docs: no fallback
/// happens after this value is returned.
pub struct RoutedStream {
    pub account_id: AccountId,
    pub model_id: String,
    /// Every attempt up to and including the one that started streaming.
    pub attempts: Vec<Attempt>,
    pub omitted_messages: usize,
    /// Events from the chosen model; ends with `StreamEvent::Completed` on success.
    pub stream: EventStream,
}

/// The routing decision for a request, without sending anything.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoutingExplanation {
    pub task_kind: String,
    pub requirements: Requirements,
    /// Ranked best first, each with its score breakdown and reasons.
    pub candidates: Vec<Candidate>,
    pub exclusions: Vec<Exclusion>,
    /// The model that would be tried first.
    pub chosen: Option<ModelRef>,
    /// One sentence for the UI.
    pub summary: String,
}
