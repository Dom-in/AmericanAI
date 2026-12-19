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
