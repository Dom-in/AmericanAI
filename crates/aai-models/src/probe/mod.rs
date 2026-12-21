//! Capability probe for local models (FG-08).
//!
//! Before staffing gives a local model a position, the owner can check what
//! it really does on their hardware, since a model's listed capabilities say
//! little about a given quantisation:
//!
//! - **tools**: a tiny round trip with one fake tool (no real tool runs);
//! - **structured output**: valid JSON for a small schema;
//! - **context**: the largest prompt (up to a configurable bound) after which
//!   the model still recalls a code given at its very start, tried in
//!   doubling steps and stopped at the first failure, so it stays cheap;
//! - **speed**: output tokens per second over one short generation.
//!
//! The probe talks to the account's own adapter ([`ModelProvider`]), so it
//! tests the same request path employees use. Whether an account may be
//! probed at all (loopback only, never a cloud model) is decided by
//! `aai_gateway::probe_allowed`; this module only runs the checks.

mod checks;

pub use checks::ToolQuestion;

use aai_gateway::{ModelProvider, ProviderError};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Smallest and largest context bound the owner may set.
pub const MIN_CONTEXT_BOUND: u32 = 1024;
pub const MAX_CONTEXT_BOUND: u32 = 131_072;
/// First context step; each further step doubles, up to the bound.
pub const FIRST_CONTEXT_STEP: u32 = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProbeConfig {
    /// Largest prompt size (tokens) the context check tries.
    pub context_bound: u32,
    /// Longest wait for one request. A model loading for the first time can
    /// take a while; a hung server must not hang the probe.
    pub request_timeout_secs: u64,
}

impl Default for ProbeConfig {
    fn default() -> Self {
        Self {
            context_bound: 8192,
            request_timeout_secs: 120,
        }
    }
}

impl ProbeConfig {
    /// The bound clamped to the allowed range, and to the model's own listed
    /// window when that is smaller.
    pub fn effective_bound(&self, listed_window: Option<u32>) -> u32 {
        let b = self
            .context_bound
            .clamp(MIN_CONTEXT_BOUND, MAX_CONTEXT_BOUND);
        listed_window.map_or(b, |w| b.min(w.max(MIN_CONTEXT_BOUND)))
    }

    pub(crate) fn timeout(&self) -> Duration {
        Duration::from_secs(self.request_timeout_secs.clamp(5, 900))
    }
}

/// Prompt sizes the context check tries, smallest first.
pub fn context_steps(bound: u32) -> Vec<u32> {
    let mut steps = Vec::new();
    let mut s = FIRST_CONTEXT_STEP.min(bound);
    while s < bound {
        steps.push(s);
        s = s.saturating_mul(2);
    }
    steps.push(bound);
    steps
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Passed,
    /// The model answered, but not as asked.
    Failed,
    /// No usable answer: server down, timeout, or the request was refused.
    /// Says nothing about the model's ability.
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckOutcome {
    pub verdict: Verdict,
    /// What was seen, in plain words.
    pub detail: String,
}

impl CheckOutcome {
    pub fn passed(detail: impl Into<String>) -> Self {
        Self::new(Verdict::Passed, detail)
    }
    pub fn failed(detail: impl Into<String>) -> Self {
        Self::new(Verdict::Failed, detail)
    }
    pub fn error(detail: impl Into<String>) -> Self {
        Self::new(Verdict::Error, detail)
    }
    fn new(verdict: Verdict, detail: impl Into<String>) -> Self {
        Self {
            verdict,
            detail: detail.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextCheck {
    pub outcome: CheckOutcome,
    /// The bound used (after clamping).
    pub bound: u32,
    /// Largest step passed; `None` when none was.
    pub passed_tokens: Option<u32>,
    /// First step failed; `None` when every step passed or a step errored.
    pub failed_at: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeedCheck {
    pub outcome: CheckOutcome,
    /// Output tokens per second, end to end (includes prompt processing).
    pub tokens_per_sec: Option<f64>,
    pub output_tokens: Option<u32>,
    pub elapsed_ms: u64,
}

/// What one probe found.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProbeChecks {
    pub tools: CheckOutcome,
    pub structured_output: CheckOutcome,
    pub context: ContextCheck,
    pub speed: SpeedCheck,
    pub started_at: DateTime<Utc>,
    pub finished_at: DateTime<Utc>,
}

/// Run every check against `model_id` through `provider`, in order: tools,
/// structured output, speed, context (the largest requests last).
pub async fn run_probe(
    provider: &dyn ModelProvider,
    model_id: &str,
    cfg: &ProbeConfig,
    listed_window: Option<u32>,
) -> ProbeChecks {
    let started_at = aai_core::now();
    let c = checks::Checker {
        provider,
        model: model_id,
        timeout: cfg.timeout(),
    };
    let tools = c.tools().await;
    let structured_output = c.structured_output().await;
    let speed = c.speed().await;
    let context = c.context(cfg.effective_bound(listed_window)).await;
    ProbeChecks {
        tools,
        structured_output,
        context,
        speed,
        started_at,
        finished_at: aai_core::now(),
    }
}

/// A request error as an `Error` outcome. The message is the adapter's,
/// which never contains credentials (none are used for local servers).
pub(crate) fn request_error(e: &ProviderError) -> CheckOutcome {
    CheckOutcome::error(format!("the request failed: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_double_up_to_the_bound() {
        assert_eq!(context_steps(8192), vec![1024, 2048, 4096, 8192]);
        assert_eq!(context_steps(3000), vec![1024, 2048, 3000]);
        assert_eq!(context_steps(1024), vec![1024]);
    }

    #[test]
    fn bound_is_clamped_and_capped_by_the_listed_window() {
        let cfg = ProbeConfig {
            context_bound: 1_000_000,
            ..Default::default()
        };
        assert_eq!(cfg.effective_bound(None), MAX_CONTEXT_BOUND);
        assert_eq!(cfg.effective_bound(Some(4096)), 4096);
        let small = ProbeConfig {
            context_bound: 10,
            ..Default::default()
        };
        assert_eq!(small.effective_bound(None), MIN_CONTEXT_BOUND);
        assert_eq!(small.effective_bound(Some(100)), MIN_CONTEXT_BOUND);
    }
}
