//! Inputs and results of candidate selection.

use crate::context::FitOptions;
use crate::request::{Capability, ModelRef, Requirements};
use crate::scoring::{ScoreBreakdown, ScoringWeights};
use crate::stats::ModelStats;
use aai_core::id::AccountId;
use aai_gateway::{Pricing, ProviderAccount, ProviderKind, RegisteredModel};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;

/// Everything selection needs to know, captured at one instant.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub accounts: Vec<ProviderAccount>,
    pub models: Vec<RegisteredModel>,
    /// Statistics rows; only those matching the request's task kind are used.
    pub stats: Vec<ModelStats>,
    /// Known spend per account since the start of the current month.
    pub month_spend_usd: HashMap<AccountId, f64>,
    pub now: DateTime<Utc>,
}

/// Tunables for selection and scoring.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SelectionConfig {
    /// History is ignored until a model has this many samples for the task kind.
    pub min_samples: u64,
    /// Pseudo-samples pulling measured rates towards neutral (see `ModelStats`).
    pub prior_strength: f64,
    /// Replace the objective's default weights.
    pub weights: Option<ScoringWeights>,
    /// How context fitting trims a conversation for a smaller model.
    pub fit: FitOptions,
}

impl Default for SelectionConfig {
    fn default() -> Self {
        Self {
            min_samples: 5,
            prior_strength: 5.0,
            weights: None,
            fit: FitOptions::default(),
        }
    }
}

/// A model that may serve the request, with the reasoning behind its rank.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Candidate {
    pub account_id: AccountId,
    pub model_id: String,
    pub account_name: String,
    pub model_name: String,
    pub provider: ProviderKind,
    /// Runs on the user's own hardware.
    pub local: bool,
    pub context_window: Option<u32>,
    /// The most output the model gives in one answer, when known. A limit
    /// set under a routing cost ceiling is never above it.
    #[serde(default)]
    pub max_output_tokens: Option<u32>,
    pub pricing: Option<Pricing>,
    /// Estimated cost of this request (prompt estimate plus the full output
    /// reserve). `None` when pricing is unknown; never assumed to be zero.
    pub estimated_cost_usd: Option<f64>,
    /// User-assigned tier, if any.
    pub tier: Option<u8>,
    /// Matches the user's pin: always ranked first.
    pub pinned: bool,
    /// Every required capability is confirmed. Candidates with merely
    /// "unknown" support rank below all candidates with confirmed support.
    pub capability_certain: bool,
    /// The conversation must be trimmed to fit this model's context window.
    /// Such candidates rank below all candidates that fit as-is.
    pub needs_context_fitting: bool,
    /// Weighted score in `0.0..=1.0`; equals `breakdown.total`.
    pub score: f64,
    pub breakdown: ScoreBreakdown,
    /// Human-readable notes for the UI's "why this model?".
    pub reasons: Vec<String>,
}

impl Candidate {
    pub fn model_ref(&self) -> ModelRef {
        ModelRef::new(self.account_id, self.model_id.clone())
    }
}

/// Why a model was not eligible. Each excluded model reports one reason: the
/// most permanent one that applies (a model without vision is reported as
/// such even if its account is also cooling down).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ExclusionReason {
    AccountMissing,
    AccountExcluded,
    ProviderExcluded {
        provider: ProviderKind,
    },
    ModelExcluded,
    WrongAccountGroup {
        required: String,
    },
    NotLocal,
    ModelDisabled,
    ModelUnavailable,
    MissingCapability {
        capability: Capability,
    },
    TierAboveMax {
        tier: u8,
        max: u8,
    },
    ContextTooSmall {
        window: u32,
        needed: u32,
    },
    OverCostCap {
        estimated_usd: f64,
        cap_usd: f64,
    },
    UnknownPricing,
    AccountDisabled,
    MonthlyLimitReached {
        limit_usd: f64,
        spent_usd: f64,
    },
    AccountCoolingDown {
        until: DateTime<Utc>,
    },
    /// A circuit breaker on this model, its account or its provider is open
    /// (see [`crate::fallback`]). `until` is `None` when the owner must act.
    CircuitOpen {
        scope: crate::fallback::BreakerScope,
        until: Option<DateTime<Utc>>,
        cause: crate::fallback::FailureKind,
        needs_owner: bool,
    },
    /// The caller reported this model as already failed for the current work.
    AlreadyFailed,
    /// An OpenAI API key and a ChatGPT plan are paid for differently, so one
    /// never replaces the other unless the owner listed both.
    NeedsOwnerChoice,
    /// Practice mode answers nothing real, so it never replaces a real AI.
    PracticeMode,
    /// The owner allows only the models in the employee's fallback chain.
    NotInFallbackChain,
    /// It costs more than the model the owner chose for this work, or its
    /// price is not known.
    CostsMoreThanChosen,
    /// The employee's candidate filter refused this model (e.g. too weak for the position).
    NotEligible {
        reasons: Vec<String>,
    },
}

impl fmt::Display for ExclusionReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AccountMissing => write!(f, "account no longer exists"),
            Self::AccountExcluded => write!(f, "account excluded by preferences"),
            Self::ProviderExcluded { provider } => write!(
                f,
                "provider {} excluded by preferences",
                provider.descriptor().name
            ),
            Self::ModelExcluded => write!(f, "model excluded by preferences"),
            Self::WrongAccountGroup { required } => {
                write!(f, "account not in group \"{required}\"")
            }
            Self::NotLocal => write!(f, "not a local model (local only requested)"),
            Self::ModelDisabled => write!(f, "model disabled by user"),
            Self::ModelUnavailable => write!(f, "model no longer offered by its account"),
            Self::MissingCapability { capability } => {
                write!(f, "no {} support", capability.label())
            }
            Self::TierAboveMax { max, .. } => {
                write!(f, "model tier above the allowed maximum of {max}")
            }
            Self::ContextTooSmall { needed, .. } => {
                write!(f, "context window too small (about {needed} tokens needed)")
            }
            Self::OverCostCap { cap_usd, .. } => {
                write!(f, "estimated cost above the ${cap_usd} per-request cap")
            }
            Self::UnknownPricing => write!(f, "pricing unknown (known pricing required)"),
            Self::AccountDisabled => write!(f, "account disabled"),
            Self::MonthlyLimitReached { limit_usd, .. } => {
                write!(f, "account reached its ${limit_usd} monthly spend limit")
            }
            Self::AccountCoolingDown { until } => {
                write!(f, "account in cooldown until {} UTC", until.format("%H:%M"))
            }
            Self::CircuitOpen {
                scope,
                until,
                cause,
                needs_owner,
            } => match (needs_owner, until) {
                (true, _) | (false, None) => write!(
                    f,
                    "{} paused after {cause}: needs the owner's attention",
                    scope.as_str()
                ),
                (false, Some(until)) => write!(
                    f,
                    "{} paused after {cause} until {} UTC",
                    scope.as_str(),
                    until.format("%H:%M")
                ),
            },
            Self::NeedsOwnerChoice => write!(
                f,
                "a ChatGPT plan and an OpenAI API key never replace each other by themselves; choose this account to use it"
            ),
            Self::PracticeMode => write!(
                f,
                "practice mode is not a real AI and never takes over from one"
            ),
            Self::AlreadyFailed => write!(f, "already failed for this work"),
            Self::NotInFallbackChain => write!(f, "not in the employee's fallback chain"),
            Self::CostsMoreThanChosen => {
                write!(f, "it may cost more than the model chosen for this work")
            }
            Self::NotEligible { reasons } => {
                write!(f, "not eligible for this employee: {}", reasons.join("; "))
            }
        }
    }
}

/// One excluded model and why.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Exclusion {
    pub account_id: AccountId,
    pub model_id: String,
    /// Empty when the account no longer exists.
    pub account_name: String,
    pub reason: ExclusionReason,
}

/// No model can serve the request. `Display` explains which filters removed
/// the models, e.g. "3 models excluded: no vision support; 2 excluded: account
/// in cooldown until 14:32 UTC".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoRoute {
    pub exclusions: Vec<Exclusion>,
}

impl NoRoute {
    /// Exclusion reasons with how many models each removed, most common first.
    pub fn reason_counts(&self) -> Vec<(String, usize)> {
        let mut counts: Vec<(String, usize)> = Vec::new();
        for e in &self.exclusions {
            let text = e.reason.to_string();
            match counts.iter_mut().find(|(t, _)| *t == text) {
                Some((_, n)) => *n += 1,
                None => counts.push((text, 1)),
            }
        }
        // Stable sort: ties keep first-seen order.
        counts.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        counts
    }
}

impl fmt::Display for NoRoute {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.exclusions.is_empty() {
            return write!(
                f,
                "no model can serve this request: no models are registered (connect an account and discover its models)"
            );
        }
        write!(f, "no model can serve this request: ")?;
        for (i, (reason, n)) in self.reason_counts().iter().enumerate() {
            if i == 0 {
                write!(
                    f,
                    "{n} {} excluded: {reason}",
                    if *n == 1 { "model" } else { "models" }
                )?;
            } else {
                write!(f, "; {n} excluded: {reason}")?;
            }
        }
        Ok(())
    }
}

impl std::error::Error for NoRoute {}

/// Outcome of selection: ranked candidates plus everything that was excluded.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Selection {
    pub requirements: Requirements,
    /// Best first.
    pub candidates: Vec<Candidate>,
    pub exclusions: Vec<Exclusion>,
}

impl Selection {
    /// The ranked candidates, or a [`NoRoute`] explaining why there are none.
    pub fn into_candidates(self) -> Result<Vec<Candidate>, NoRoute> {
        if self.candidates.is_empty() {
            Err(NoRoute {
                exclusions: self.exclusions,
            })
        } else {
            Ok(self.candidates)
        }
    }
}
