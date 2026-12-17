//! Transparent candidate scoring.
//!
//! Every eligible model gets nine component scores, each in `0.0..=1.0`, and
//! the final score is their weighted average. The components and the weights
//! are returned with each candidate ([`ScoreBreakdown`]) so the UI can show
//! exactly why one model ranked above another.
//!
//! Design rules:
//!
//! * No knowledge of real models. Quality comes from the tier the *user*
//!   assigned; a model without a tier is neutral (0.5), not guessed.
//! * Unknown is never good news. An unknown price scores below any
//!   known-cheap price and is never treated as free; an unmeasured model is
//!   neutral, not fast or reliable.
//! * Measurements only count past a minimum sample size and are smoothed.

use crate::request::{Complexity, Objective};
use crate::stats::ModelStats;
use aai_gateway::HealthStatus;
use serde::{Deserialize, Serialize};

/// Score given when nothing is known (tier not set, no history).
pub const NEUTRAL: f64 = 0.5;

/// Cost score of a model whose price is unknown: slightly below neutral, far
/// below a known-free model (1.0). Unknown is not free.
pub const UNKNOWN_PRICE_SCORE: f64 = 0.4;

/// Relative importance of each component. Any non-negative values work; the
/// total score is normalised by their sum.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ScoringWeights {
    pub capability: f64,
    pub tier_fit: f64,
    pub cost: f64,
    pub speed: f64,
    pub reliability: f64,
    pub priority: f64,
    pub strengths: f64,
    pub health: f64,
    pub preferred: f64,
}

impl ScoringWeights {
    /// Default weights for an objective.
    pub fn for_objective(objective: Objective) -> Self {
        let balanced = Self {
            capability: 1.0,
            tier_fit: 2.0,
            cost: 1.5,
            speed: 1.0,
            reliability: 2.0,
            priority: 1.0,
            strengths: 1.5,
            health: 1.0,
            preferred: 3.0,
        };
        match objective {
            Objective::Balanced => balanced,
            Objective::Cheapest => Self {
                cost: 6.0,
                tier_fit: 1.0,
                speed: 0.5,
                reliability: 1.5,
                ..balanced
            },
            Objective::Best => Self {
                tier_fit: 5.0,
                reliability: 3.0,
                cost: 0.0,
                speed: 0.5,
                ..balanced
            },
            Objective::Fastest => Self {
                speed: 6.0,
                tier_fit: 1.0,
                cost: 0.5,
                reliability: 1.5,
                ..balanced
            },
        }
    }

    fn pairs(&self, b: &ScoreBreakdown) -> [(f64, f64); 9] {
        [
            (self.capability, b.capability),
            (self.tier_fit, b.tier_fit),
            (self.cost, b.cost),
            (self.speed, b.speed),
            (self.reliability, b.reliability),
            (self.priority, b.priority),
            (self.strengths, b.strengths),
            (self.health, b.health),
            (self.preferred, b.preferred),
        ]
    }
}

/// Per-candidate component scores (each `0.0..=1.0`), the weights applied and
/// the resulting total (weighted average, also `0.0..=1.0`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ScoreBreakdown {
    /// Share of the required capabilities that are confirmed (not merely "unknown").
    pub capability: f64,
    /// How well the user-assigned tier matches the request's complexity.
    pub tier_fit: f64,
    /// Cheaper is higher; unknown price is [`UNKNOWN_PRICE_SCORE`].
    pub cost: f64,
    /// Measured latency relative to the fastest measured candidate.
    pub speed: f64,
    /// Measured success and verified-work rates for this task kind.
    pub reliability: f64,
    /// Account priority (the user's preferred account order).
    pub priority: f64,
    /// Whether the model's strength hints match the task kind.
    pub strengths: f64,
    /// Account health; degraded accounts are penalised.
    pub health: f64,
    /// Whether the user listed this model as preferred, or made it its
    /// account's default model.
    pub preferred: f64,
    pub weights: ScoringWeights,
    pub total: f64,
}

impl ScoreBreakdown {
    /// Fill in `total` from the components and weights.
    pub fn finalize(mut self) -> Self {
        let pairs = self.weights.pairs(&self);
        let weight_sum: f64 = pairs.iter().map(|(w, _)| w.max(0.0)).sum();
        self.total = if weight_sum > 0.0 {
            pairs
                .iter()
                .map(|(w, v)| w.max(0.0) * v.clamp(0.0, 1.0))
                .sum::<f64>()
                / weight_sum
        } else {
            0.0
        };
        self
    }
}

/// Share of required capabilities whose support is confirmed. With no
/// requirements every model is equally certain (1.0).
pub fn capability_score(confirmed: usize, required: usize) -> f64 {
    if required == 0 {
        1.0
    } else {
        confirmed as f64 / required as f64
    }
}

/// Fit between the user-assigned tier (1 to 5) and the request complexity.
///
/// * No tier set: neutral.
/// * Under-powered: drops quickly (0.6, 0.3, 0.0 for one, two, three tiers short).
/// * Exact match: 1.0.
/// * Over-powered: mildly penalised (wasteful), except under
///   [`Objective::Best`] where stronger is simply better.
pub fn tier_fit_score(tier: Option<u8>, complexity: Complexity, objective: Objective) -> f64 {
    let Some(tier) = tier else { return NEUTRAL };
    let tier = i32::from(tier.clamp(1, 5));
    let target = i32::from(complexity.target_tier());
    if tier < target {
        (0.9 - 0.3 * f64::from(target - tier)).max(0.0)
    } else if objective == Objective::Best {
        // At or above target: 0.8 at the lowest tier up to 1.0 at the top tier.
        0.8 + 0.05 * f64::from(tier - 1)
    } else {
        (1.0 - 0.1 * f64::from(tier - target)).max(0.0)
    }
}

/// Cost relative to the other candidates with a known price: the cheapest
/// scores 1.0 and the most expensive 0.0. `range` is the (min, max) estimated
/// cost over candidates with known pricing.
pub fn cost_score(estimated_cost_usd: Option<f64>, range: Option<(f64, f64)>) -> f64 {
    match (estimated_cost_usd, range) {
        (Some(cost), Some((min, max))) if max > min => {
            (1.0 - (cost - min) / (max - min)).clamp(0.0, 1.0)
        }
        (Some(_), _) => 1.0,
        (None, _) => UNKNOWN_PRICE_SCORE,
    }
}

/// Speed relative to the fastest *measured* candidate (`fastest / mine`, so a
/// model twice as slow scores 0.5). Neutral when this model is unmeasured or
/// there is nothing to compare against.
pub fn speed_score(
    avg_latency_ms: Option<f64>,
    fastest_ms: Option<f64>,
    measured_candidates: usize,
) -> f64 {
    match (avg_latency_ms, fastest_ms) {
        (Some(mine), Some(fastest)) if measured_candidates >= 2 && mine > 0.0 => {
            (fastest / mine).clamp(0.0, 1.0)
        }
        (Some(_), Some(_)) if measured_candidates >= 2 => 1.0,
        _ => NEUTRAL,
    }
}

/// Measured average latency, trusted only past `min_samples` successes.
pub fn trusted_latency_ms(stats: Option<&ModelStats>, min_samples: u64) -> Option<f64> {
    stats
        .filter(|s| s.successes >= min_samples.max(1))
        .and_then(ModelStats::avg_latency_ms)
}

/// Reliability from history for this task kind: the smoothed request success
/// rate and, when the task engine has given enough feedback, the smoothed
/// verified-work pass rate (averaged). Neutral below `min_samples`.
pub fn reliability_score(stats: Option<&ModelStats>, min_samples: u64, prior_strength: f64) -> f64 {
    let Some(s) = stats else { return NEUTRAL };
    let min = min_samples.max(1);
    let request_rate = (s.requests >= min).then(|| s.smoothed_success_rate(prior_strength));
    let verified_rate =
        (s.verified_total() >= min).then(|| s.smoothed_verified_rate(prior_strength));
    match (request_rate, verified_rate) {
        (Some(a), Some(b)) => (a + b) / 2.0,
        (Some(a), None) => a,
        (None, Some(b)) => b,
        (None, None) => NEUTRAL,
    }
}

/// Account priority relative to the other candidates (lower number is
/// preferred): best priority scores 1.0, worst 0.0, all-equal 1.0.
pub fn priority_score(priority: i64, range: (i64, i64)) -> f64 {
    let (min, max) = range;
    if max <= min {
        1.0
    } else {
        (1.0 - (priority.saturating_sub(min)) as f64 / (max.saturating_sub(min)) as f64)
            .clamp(0.0, 1.0)
    }
}

/// 1.0 when one of the model's strength hints matches the task kind (the whole
/// label or one of its words, e.g. "rust" for "rust_development"), else 0.0.
pub fn strengths_score(strengths: &[String], task_kind: &str) -> f64 {
    let kind = task_kind.trim().to_lowercase();
    let words = |s: &str| {
        s.split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    let kind_words = words(&kind);
    let matched = strengths.iter().any(|s| {
        let s = s.trim().to_lowercase();
        !s.is_empty() && (s == kind || words(&s).iter().any(|w| kind_words.contains(w)))
    });
    if matched { 1.0 } else { 0.0 }
}

/// Healthy accounts score 1.0; accounts never used yet slightly less;
/// degraded accounts (recent rate limits or server errors) are penalised.
pub fn health_score(status: HealthStatus) -> f64 {
    match status {
        HealthStatus::Healthy => 1.0,
        HealthStatus::Unknown => 0.8,
        HealthStatus::Degraded => 0.3,
        // Only reachable once the cooldown has lapsed: usable, but unproven.
        HealthStatus::Unavailable => 0.2,
    }
}

/// Preference score of the model an account is configured to prefer
/// (`ProviderAccount::default_model`): a clear boost, but below a model the
/// request itself lists first.
pub const ACCOUNT_DEFAULT_SCORE: f64 = 0.8;

/// 1.0 for the user's first preferred model, slightly less for later entries
/// (never below 0.5); [`ACCOUNT_DEFAULT_SCORE`] for its account's default
/// model; 0.0 otherwise. When both apply the higher wins.
pub fn preferred_score(model_id: &str, preferred: &[String], account_default: Option<&str>) -> f64 {
    let listed = match preferred.iter().position(|p| p == model_id) {
        Some(index) => (1.0 - 0.1 * index as f64).max(0.5),
        None => 0.0,
    };
    let default = if account_default == Some(model_id) {
        ACCOUNT_DEFAULT_SCORE
    } else {
        0.0
    };
    listed.max(default)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aai_core::id::AccountId;

    fn stats(requests: u64, successes: u64, latency_total: u64) -> ModelStats {
        ModelStats {
            account_id: AccountId::new(),
            model_id: "m".into(),
            task_kind: "x".into(),
            requests,
            successes,
            total_latency_ms: latency_total,
            input_tokens: 0,
            output_tokens: 0,
            known_cost_usd: 0.0,
            verified_passes: 0,
            verified_failures: 0,
            updated_at: aai_core::now(),
        }
    }

    #[test]
    fn unknown_tier_is_neutral_and_never_beats_a_matching_tier() {
        for c in [
            Complexity::Trivial,
            Complexity::Moderate,
            Complexity::Frontier,
        ] {
            assert_eq!(tier_fit_score(None, c, Objective::Balanced), NEUTRAL);
            assert!(tier_fit_score(Some(c.target_tier()), c, Objective::Balanced) > NEUTRAL);
        }
    }

    #[test]
    fn underpowered_is_worse_than_overpowered() {
        let under = tier_fit_score(Some(2), Complexity::Complex, Objective::Balanced);
        let over = tier_fit_score(Some(5), Complexity::Moderate, Objective::Balanced);
        let exact = tier_fit_score(Some(4), Complexity::Complex, Objective::Balanced);
        assert!(under < over && over < exact, "{under} {over} {exact}");
        assert_eq!(
            tier_fit_score(Some(1), Complexity::Frontier, Objective::Balanced),
            0.0
        );
    }

    #[test]
    fn best_objective_prefers_the_strongest_sufficient_tier() {
        let t3 = tier_fit_score(Some(3), Complexity::Moderate, Objective::Best);
        let t5 = tier_fit_score(Some(5), Complexity::Moderate, Objective::Best);
        assert!(t5 > t3);
        assert!(
            tier_fit_score(Some(5), Complexity::Moderate, Objective::Balanced)
                < tier_fit_score(Some(3), Complexity::Moderate, Objective::Balanced)
        );
    }

    #[test]
    fn unknown_price_is_never_scored_as_free() {
        let range = Some((0.0, 2.0));
        let free = cost_score(Some(0.0), range);
        let unknown = cost_score(None, range);
        let priciest = cost_score(Some(2.0), range);
        assert_eq!(free, 1.0);
        assert_eq!(unknown, UNKNOWN_PRICE_SCORE);
        assert!(unknown < free && unknown < NEUTRAL && unknown > priciest);
        assert_eq!(
            cost_score(None, None),
            UNKNOWN_PRICE_SCORE,
            "unknown stays penalised even with nothing to compare"
        );
    }

    #[test]
    fn speed_needs_a_comparison() {
        assert_eq!(speed_score(Some(100.0), Some(100.0), 1), NEUTRAL);
        assert_eq!(speed_score(None, Some(100.0), 3), NEUTRAL);
        assert_eq!(speed_score(Some(100.0), Some(100.0), 2), 1.0);
        assert_eq!(speed_score(Some(400.0), Some(100.0), 2), 0.25);
    }

    #[test]
    fn history_counts_only_past_the_sample_threshold() {
        let lucky = stats(4, 4, 400);
        assert_eq!(reliability_score(Some(&lucky), 5, 5.0), NEUTRAL);
        assert_eq!(trusted_latency_ms(Some(&lucky), 5), None);
        let proven = stats(5, 5, 500);
        assert!(reliability_score(Some(&proven), 5, 5.0) > NEUTRAL);
        assert_eq!(trusted_latency_ms(Some(&proven), 5), Some(100.0));
        let flaky = stats(20, 4, 400);
        assert!(reliability_score(Some(&flaky), 5, 5.0) < NEUTRAL);
        assert_eq!(reliability_score(None, 5, 5.0), NEUTRAL);
    }

    #[test]
    fn verified_feedback_pulls_reliability_down_when_work_fails_review() {
        let mut s = stats(50, 50, 5_000);
        let before = reliability_score(Some(&s), 5, 5.0);
        s.verified_failures = 20;
        s.verified_passes = 2;
        let after = reliability_score(Some(&s), 5, 5.0);
        assert!(after < before - 0.2, "{before} -> {after}");
    }

    #[test]
    fn strengths_match_whole_label_or_a_word_of_it() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(strengths_score(&s(&["Rust"]), "rust_development"), 1.0);
        assert_eq!(
            strengths_score(&s(&["rust_development"]), "Rust_Development"),
            1.0
        );
        assert_eq!(
            strengths_score(&s(&["writing", ""]), "rust_development"),
            0.0
        );
        assert_eq!(strengths_score(&[], "research"), 0.0);
    }

    #[test]
    fn priority_and_preference_scores() {
        assert_eq!(priority_score(10, (10, 100)), 1.0);
        assert_eq!(priority_score(100, (10, 100)), 0.0);
        assert_eq!(priority_score(7, (7, 7)), 1.0);
        let preferred = vec!["a".to_string(), "b".to_string()];
        assert_eq!(preferred_score("a", &preferred, None), 1.0);
        assert_eq!(preferred_score("b", &preferred, None), 0.9);
        assert_eq!(preferred_score("c", &preferred, None), 0.0);
        assert_eq!(
            preferred_score("c", &preferred, Some("c")),
            ACCOUNT_DEFAULT_SCORE
        );
        assert_eq!(preferred_score("a", &preferred, Some("a")), 1.0);
        assert_eq!(preferred_score("c", &[], Some("other")), 0.0);
    }

    #[test]
    fn total_is_a_weighted_average_in_unit_range() {
        let weights = ScoringWeights::for_objective(Objective::Balanced);
        let all = |v: f64| {
            ScoreBreakdown {
                capability: v,
                tier_fit: v,
                cost: v,
                speed: v,
                reliability: v,
                priority: v,
                strengths: v,
                health: v,
                preferred: v,
                weights,
                total: 0.0,
            }
            .finalize()
            .total
        };
        assert!((all(1.0) - 1.0).abs() < 1e-12);
        assert_eq!(all(0.0), 0.0);
        assert!((all(0.5) - 0.5).abs() < 1e-12);
    }

    #[test]
    fn degraded_accounts_score_below_healthy_ones() {
        assert!(health_score(HealthStatus::Degraded) < health_score(HealthStatus::Unknown));
        assert!(health_score(HealthStatus::Unknown) < health_score(HealthStatus::Healthy));
    }
}
