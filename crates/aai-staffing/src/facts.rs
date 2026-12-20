//! Inputs: what the owner has connected, what the catalogue reports about each
//! model, and what the app measured from its own reviews.
//!
//! These are small local types and two traits ([`ModelCatalogue`],
//! [`ReviewStatsSource`]) rather than dependencies on the gateway, the model
//! catalogue or the task crates. The app fills them from whatever source is
//! current (see `WIRING.md`). Nothing here knows a model by name: every fact
//! comes from the caller.

use aai_core::id::AccountId;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;

/// A model as offered by a provider. Tiers, overrides and eligibility are per
/// key, not per account: the same model on two accounts is the same model.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ModelKey {
    /// Snake_case provider kind, as the gateway stores it (e.g. `"open_ai"`).
    pub provider: String,
    pub model_id: String,
}

impl ModelKey {
    pub fn new(provider: impl Into<String>, model_id: impl Into<String>) -> Self {
        Self {
            provider: provider.into().trim().to_string(),
            model_id: model_id.into().trim().to_string(),
        }
    }

    pub fn is_blank(&self) -> bool {
        self.provider.is_empty() || self.model_id.is_empty()
    }
}

impl fmt::Display for ModelKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.provider, self.model_id)
    }
}

/// Whether the catalogue reports a capability. `Unknown` never counts as yes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Support {
    Yes,
    No,
    #[default]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Capabilities {
    pub tools: Support,
    pub reasoning: Support,
    pub structured_output: Support,
    pub vision: Support,
}

/// What a model costs, as far as anyone knows. An unknown price is never
/// treated as free.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Price {
    /// Runs on the owner's own hardware: no per-token charge.
    Local,
    /// The provider reports this model as free on the connected account.
    FreeTier,
    /// Included in a flat-rate subscription the owner signed in with (no
    /// per-token charge, but usage limits apply).
    Subscription,
    /// Known USD price per million tokens.
    Paid {
        input_per_mtok: f64,
        output_per_mtok: f64,
    },
    /// Nobody reported a price.
    Unknown,
}

impl Price {
    /// A known price, or `Unknown` when a rate is missing, negative or not finite.
    pub fn paid(input_per_mtok: f64, output_per_mtok: f64) -> Self {
        let valid = |v: f64| v.is_finite() && v >= 0.0;
        if valid(input_per_mtok) && valid(output_per_mtok) {
            Price::Paid {
                input_per_mtok,
                output_per_mtok,
            }
        } else {
            Price::Unknown
        }
    }

    /// Ordering class for "cost first": local, free tier, subscription,
    /// known price, unknown.
    pub fn cost_class(self) -> u8 {
        match self {
            Price::Local => 0,
            Price::FreeTier => 1,
            Price::Subscription => 2,
            Price::Paid { .. } => 3,
            Price::Unknown => 4,
        }
    }

    /// Input plus output USD per million tokens, for known prices only.
    pub fn known_total(self) -> Option<f64> {
        match self {
            Price::Paid {
                input_per_mtok,
                output_per_mtok,
            } => Some(input_per_mtok + output_per_mtok),
            Price::Local | Price::FreeTier | Price::Subscription => Some(0.0),
            Price::Unknown => None,
        }
    }

    pub fn describe(self) -> String {
        match self {
            Price::Local => "runs locally, no per-token charge".into(),
            Price::FreeTier => "free tier".into(),
            Price::Subscription => "included in your subscription".into(),
            Price::Paid {
                input_per_mtok,
                output_per_mtok,
            } => format!("${input_per_mtok:.2} in / ${output_per_mtok:.2} out per million tokens"),
            Price::Unknown => "price unknown (not counted as free)".into(),
        }
    }
}

/// What the local-model capability probe measured (aai-models `probe`,
/// latest run for this exact model id). Measured beats reported: a check
/// the model failed overrides whatever the catalogue lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProbeFacts {
    /// `Some(true)` passed, `Some(false)` failed; `None` when not run or when
    /// the server gave no usable answer (that says nothing about the model).
    pub tools: Option<bool>,
    pub structured_output: Option<bool>,
    /// Largest prompt (tokens) after which the model still recalled its start.
    pub context_passed: Option<u32>,
    /// First prompt size at which it did not.
    pub context_failed_at: Option<u32>,
}

/// What the catalogue reports about one model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelFacts {
    pub key: ModelKey,
    pub display_name: String,
    /// Runs on the owner's machine (Ollama, LM Studio, ...).
    pub local: bool,
    pub capabilities: Capabilities,
    pub context_window: Option<u32>,
    pub price: Price,
    /// The latest capability probe, for local models the owner probed.
    #[serde(default)]
    pub probe: Option<ProbeFacts>,
}

impl ModelFacts {
    /// A model about which nothing is reported.
    pub fn bare(key: ModelKey) -> Self {
        Self {
            display_name: key.model_id.clone(),
            key,
            local: false,
            capabilities: Capabilities::default(),
            context_window: None,
            price: Price::Unknown,
            probe: None,
        }
    }

    fn measured(&self, pick: fn(&ProbeFacts) -> Option<bool>, listed: Support) -> Support {
        match self.probe.as_ref().and_then(pick) {
            Some(true) => Support::Yes,
            Some(false) => Support::No,
            None => listed,
        }
    }

    /// Tool use: the probe's result when there is one, else the catalogue's.
    pub fn tools(&self) -> Support {
        self.measured(|p| p.tools, self.capabilities.tools)
    }

    pub fn structured_output(&self) -> Support {
        self.measured(|p| p.structured_output, self.capabilities.structured_output)
    }

    /// The model failed this probe check (as opposed to "not probed").
    pub fn failed_probe(&self, pick: fn(&ProbeFacts) -> Option<bool>) -> bool {
        self.probe.as_ref().and_then(pick) == Some(false)
    }

    /// The usable context window. When the probe saw the model lose the
    /// start of a prompt, the largest size it passed is the limit, whatever
    /// the listing says; otherwise the listed window, or the probe's passed
    /// size when nothing is listed.
    pub fn usable_context(&self) -> Option<u32> {
        match self.probe {
            Some(p) if p.context_failed_at.is_some() => {
                let passed = p.context_passed.unwrap_or(0);
                Some(self.context_window.map_or(passed, |w| w.min(passed)))
            }
            Some(p) => self.context_window.or(p.context_passed),
            None => self.context_window,
        }
    }
}

/// One model on one connected, enabled account.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AvailableModel {
    pub account_id: AccountId,
    pub account_name: String,
    /// The provider's display name, e.g. "OpenAI".
    pub provider_name: String,
    pub facts: ModelFacts,
}

/// The app's own measured review results for one model, from recorded
/// reviews of work that model did. Never estimated.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelReviewStats {
    pub model: ModelKey,
    /// Tasks whose work by this model reached a review decision.
    pub reviewed: u32,
    /// Of those, accepted at the first review.
    pub accepted: u32,
    /// Send-back / change-request decisions.
    pub change_requests: u32,
    /// Runs on this model that ended failed (not reviewed).
    pub failures: u32,
    /// Oldest decision counted, when known.
    pub since: Option<DateTime<Utc>>,
}

impl ModelReviewStats {
    pub fn acceptance_rate(&self) -> Option<f64> {
        (self.reviewed > 0).then(|| f64::from(self.accepted) / f64::from(self.reviewed))
    }

    /// Failures over everything attempted (reviewed plus failed).
    pub fn failure_rate(&self) -> Option<f64> {
        let attempts = self.reviewed + self.failures;
        (attempts > 0).then(|| f64::from(self.failures) / f64::from(attempts))
    }

    /// "42 of 50 reviewed tasks accepted first time (84%), 6 change requests, 2 failures".
    pub fn describe(&self) -> String {
        let pct = self
            .acceptance_rate()
            .map(|r| format!(" ({:.0}%)", r * 100.0))
            .unwrap_or_default();
        format!(
            "{} of {} reviewed tasks accepted first time{pct}, {} change requests, {} failures",
            self.accepted, self.reviewed, self.change_requests, self.failures
        )
    }
}

/// The models the owner has connected. Implemented by the app from the
/// gateway's live registry or the model catalogue.
pub trait ModelCatalogue: Send + Sync {
    /// Every (account, model) pair that is connected and enabled now.
    fn available_models(&self) -> Vec<AvailableModel>;
}

/// The app's measured review results per model.
pub trait ReviewStatsSource: Send + Sync {
    fn review_stats(&self, model: &ModelKey) -> Option<ModelReviewStats>;
}

/// A catalogue held in memory: what the app loaded for one decision.
#[derive(Debug, Clone, Default)]
pub struct CatalogueSnapshot(pub Vec<AvailableModel>);

impl ModelCatalogue for CatalogueSnapshot {
    fn available_models(&self) -> Vec<AvailableModel> {
        self.0.clone()
    }
}

/// Review statistics held in memory.
#[derive(Debug, Clone, Default)]
pub struct ReviewSnapshot(pub HashMap<ModelKey, ModelReviewStats>);

impl ReviewSnapshot {
    pub fn from_stats(stats: impl IntoIterator<Item = ModelReviewStats>) -> Self {
        Self(stats.into_iter().map(|s| (s.model.clone(), s)).collect())
    }
}

impl ReviewStatsSource for ReviewSnapshot {
    fn review_stats(&self, model: &ModelKey) -> Option<ModelReviewStats> {
        self.0.get(model).cloned()
    }
}

/// Facts per model key; the first account listing a model wins.
pub fn facts_by_key(models: &[AvailableModel]) -> HashMap<ModelKey, ModelFacts> {
    let mut out = HashMap::new();
    for m in models {
        out.entry(m.facts.key.clone())
            .or_insert_with(|| m.facts.clone());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_price_is_never_free() {
        assert_eq!(Price::Unknown.known_total(), None);
        assert!(Price::Unknown.cost_class() > Price::paid(100.0, 100.0).cost_class());
        assert_eq!(Price::paid(f64::NAN, 1.0), Price::Unknown);
        assert_eq!(Price::paid(-1.0, 1.0), Price::Unknown);
        assert!(Price::Unknown.describe().contains("not counted as free"));
    }

    #[test]
    fn review_rates() {
        let s = ModelReviewStats {
            model: ModelKey::new("p", "m"),
            reviewed: 10,
            accepted: 8,
            change_requests: 2,
            failures: 0,
            since: None,
        };
        assert_eq!(s.acceptance_rate(), Some(0.8));
        assert_eq!(s.failure_rate(), Some(0.0));
        assert!(s.describe().contains("8 of 10"));
    }

    #[test]
    fn probe_results_override_the_listing() {
        let mut f = ModelFacts::bare(ModelKey::new("ollama", "m"));
        f.capabilities.tools = Support::Yes;
        f.context_window = Some(32_768);
        assert_eq!(f.tools(), Support::Yes);
        assert_eq!(f.usable_context(), Some(32_768));
        f.probe = Some(ProbeFacts {
            tools: Some(false),
            structured_output: Some(true),
            context_passed: Some(2048),
            context_failed_at: Some(4096),
        });
        assert_eq!(f.tools(), Support::No);
        assert!(f.failed_probe(|p| p.tools));
        assert_eq!(f.structured_output(), Support::Yes);
        assert_eq!(f.usable_context(), Some(2048));
        // No usable answer from the server: the listing still stands.
        f.probe = Some(ProbeFacts {
            context_passed: Some(8192),
            ..Default::default()
        });
        assert_eq!(f.tools(), Support::Yes);
        assert_eq!(f.usable_context(), Some(32_768));
        f.context_window = None;
        assert_eq!(f.usable_context(), Some(8192));
    }
}
