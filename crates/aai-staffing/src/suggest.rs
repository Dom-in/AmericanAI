//! Tier suggestions from verifiable signals only.
//!
//! A suggestion is never applied by itself; the owner accepts or changes it.
//! It may come from, in order of weight:
//!
//! 1. the app's **own measured review results** for the model, once the
//!    sample is large enough ([`SuggestRules::min_reviews`]);
//! 2. an owner-editable **family hint** ([`FamilyHint`]): a starting guess the
//!    owner wrote or kept. The crate ships with none;
//! 3. **capabilities the catalogue reports** (tools, reasoning, context window).
//!
//! Without any of these the suggestion is [`Tier::Unrated`]. Measured results
//! and capabilities never suggest [`Tier::Frontier`]: that is the owner's
//! call (or a family hint the owner keeps). A reported limitation (no tool
//! support, a small context window) caps every suggestion at
//! [`Tier::Light`]. Every suggestion carries a "suggested from: ..." label.

use crate::facts::{ModelFacts, ModelKey, ModelReviewStats, Support};
use crate::tier::Tier;
use crate::{StaffingError, StaffingResult};
use serde::{Deserialize, Serialize};

/// Thresholds for suggestions. Owner-editable.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SuggestRules {
    /// Reviewed tasks needed before measured results count.
    pub min_reviews: u32,
    /// First-pass acceptance for a Strong suggestion.
    pub strong_acceptance: f64,
    /// Highest failure rate for a Strong suggestion.
    pub strong_max_failure_rate: f64,
    pub standard_acceptance: f64,
    pub standard_max_failure_rate: f64,
    /// Context window (tokens) that, with tools and reasoning, suggests Standard.
    pub capability_standard_context: u32,
    /// A reported context window below this caps the suggestion at Light.
    pub light_cap_context_below: u32,
}

impl Default for SuggestRules {
    fn default() -> Self {
        Self {
            min_reviews: 20,
            strong_acceptance: 0.85,
            strong_max_failure_rate: 0.05,
            standard_acceptance: 0.65,
            standard_max_failure_rate: 0.15,
            capability_standard_context: 128_000,
            light_cap_context_below: 16_000,
        }
    }
}

impl SuggestRules {
    pub fn validate(&self) -> StaffingResult<()> {
        let rate = |v: f64| v.is_finite() && (0.0..=1.0).contains(&v);
        if !(rate(self.strong_acceptance)
            && rate(self.standard_acceptance)
            && rate(self.strong_max_failure_rate)
            && rate(self.standard_max_failure_rate))
        {
            return Err(StaffingError::Invalid(
                "rates must be between 0 and 1".into(),
            ));
        }
        if self.strong_acceptance < self.standard_acceptance {
            return Err(StaffingError::Invalid(
                "the Strong acceptance threshold must not be below the Standard one".into(),
            ));
        }
        if self.min_reviews == 0 {
            return Err(StaffingError::Invalid(
                "at least one review is needed before measured results count".into(),
            ));
        }
        Ok(())
    }
}

/// An owner-editable starting guess for a model family: models whose id
/// starts with `model_prefix` (and on `provider`, when set). Shown as
/// "starting guess, owner can change". The crate ships with an empty list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FamilyHint {
    #[serde(default)]
    pub provider: Option<String>,
    pub model_prefix: String,
    pub tier: Tier,
    #[serde(default)]
    pub note: String,
}

impl FamilyHint {
    fn matches(&self, key: &ModelKey) -> bool {
        self.provider.as_ref().is_none_or(|p| *p == key.provider)
            && key.model_id.starts_with(&self.model_prefix)
    }
}

pub fn validate_hints(hints: &[FamilyHint]) -> StaffingResult<()> {
    for h in hints {
        if h.model_prefix.trim().is_empty() {
            return Err(StaffingError::Invalid(
                "a family hint needs a model id prefix".into(),
            ));
        }
    }
    Ok(())
}

/// A proposed tier and where it came from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TierSuggestion {
    pub model: ModelKey,
    pub tier: Tier,
    /// Each signal used, in plain language.
    pub sources: Vec<String>,
    /// "suggested from: ..." for the UI.
    pub label: String,
    /// Reviewed tasks behind the suggestion; `None` when reviews were not used.
    pub sample_size: Option<u32>,
    /// True when it rests on an owner-editable family hint.
    pub starting_guess: bool,
}

/// Suggest a tier for `key`. Pure and deterministic.
pub fn suggest_tier(
    key: &ModelKey,
    facts: Option<&ModelFacts>,
    stats: Option<&ModelReviewStats>,
    hints: &[FamilyHint],
    rules: &SuggestRules,
) -> TierSuggestion {
    let mut sources = Vec::new();
    let mut sample_size = None;
    let mut starting_guess = false;
    let measured = stats.filter(|s| s.reviewed >= rules.min_reviews);
    let mut tier = if let Some(s) = measured {
        sample_size = Some(s.reviewed);
        sources.push(format!("your reviews: {}", s.describe()));
        measured_tier(s, rules)
    } else {
        if let Some(s) = stats.filter(|s| s.reviewed > 0) {
            sources.push(format!(
                "only {} reviewed tasks so far ({} needed before reviews count)",
                s.reviewed, rules.min_reviews
            ));
        }
        if let Some(h) = best_hint(key, hints) {
            starting_guess = true;
            sources.push(format!(
                "family hint '{}' (starting guess, owner can change){}",
                h.model_prefix,
                if h.note.is_empty() {
                    String::new()
                } else {
                    format!(": {}", h.note)
                }
            ));
            h.tier
        } else {
            capability_tier(facts, rules, &mut sources)
        }
    };
    if let Some((cap, why)) = facts.and_then(|f| ceiling(f, rules)) {
        let above_cap = tier
            .rank()
            .is_none_or(|r| cap.rank().is_some_and(|c| r > c));
        if above_cap {
            tier = cap;
            sources.push(why);
        }
    }
    if sources.is_empty() {
        sources.push("nothing known about this model yet; rate it yourself".into());
    }
    TierSuggestion {
        model: key.clone(),
        tier,
        label: format!("suggested from: {}", sources.join("; ")),
        sources,
        sample_size,
        starting_guess,
    }
}

fn measured_tier(s: &ModelReviewStats, r: &SuggestRules) -> Tier {
    let acc = s.acceptance_rate().unwrap_or(0.0);
    let fail = s.failure_rate().unwrap_or(1.0);
    if acc >= r.strong_acceptance && fail <= r.strong_max_failure_rate {
        Tier::Strong
    } else if acc >= r.standard_acceptance && fail <= r.standard_max_failure_rate {
        Tier::Standard
    } else {
        Tier::Light
    }
}

/// The longest matching prefix wins; ties go to the provider-specific hint.
fn best_hint<'a>(key: &ModelKey, hints: &'a [FamilyHint]) -> Option<&'a FamilyHint> {
    hints
        .iter()
        .filter(|h| h.matches(key))
        .max_by_key(|h| (h.model_prefix.len(), h.provider.is_some()))
}

fn capability_tier(
    facts: Option<&ModelFacts>,
    r: &SuggestRules,
    sources: &mut Vec<String>,
) -> Tier {
    let Some(f) = facts else {
        return Tier::Unrated;
    };
    let c = f.capabilities;
    match f.context_window {
        Some(ctx)
            if c.tools == Support::Yes
                && c.reasoning == Support::Yes
                && ctx >= r.capability_standard_context =>
        {
            sources.push(format!(
                "catalogue reports tool use, reasoning and a {ctx}-token context window"
            ));
            Tier::Standard
        }
        _ => Tier::Unrated,
    }
}

/// A reported limitation that caps the suggestion.
fn ceiling(f: &ModelFacts, r: &SuggestRules) -> Option<(Tier, String)> {
    if f.failed_probe(|p| p.tools) {
        return Some((
            Tier::Light,
            "failed the tool-use probe, so at most Light".into(),
        ));
    }
    if f.capabilities.tools == Support::No {
        return Some((
            Tier::Light,
            "catalogue reports no tool use, so at most Light".into(),
        ));
    }
    match f.context_window {
        Some(ctx) if ctx < r.light_cap_context_below => Some((
            Tier::Light,
            format!("catalogue reports a {ctx}-token context window, so at most Light"),
        )),
        _ => None,
    }
}
