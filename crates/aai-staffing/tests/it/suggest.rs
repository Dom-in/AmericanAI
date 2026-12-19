use crate::common::*;
use aai_staffing::{
    FamilyHint, ModelFacts, ModelReviewStats, Price, SuggestRules, Support, Tier, suggest_tier,
};

fn stats(reviewed: u32, accepted: u32, failures: u32) -> ModelReviewStats {
    ModelReviewStats {
        model: key("p", "m"),
        reviewed,
        accepted,
        change_requests: reviewed - accepted,
        failures,
        since: None,
    }
}

fn facts() -> ModelFacts {
    model("p", "m", Price::paid(1.0, 1.0)).facts
}

#[test]
fn an_unknown_model_is_unrated() {
    let s = suggest_tier(&key("p", "m"), None, None, &[], &SuggestRules::default());
    assert_eq!(s.tier, Tier::Unrated);
    assert!(
        s.label.starts_with("suggested from: nothing known"),
        "{}",
        s.label
    );
    let bare = ModelFacts::bare(key("p", "m"));
    let s = suggest_tier(
        &key("p", "m"),
        Some(&bare),
        None,
        &[],
        &SuggestRules::default(),
    );
    assert_eq!(s.tier, Tier::Unrated);
}

#[test]
fn measured_reviews_with_enough_sample() {
    let r = SuggestRules::default();
    let k = key("p", "m");
    let f = facts();
    let strong = suggest_tier(&k, Some(&f), Some(&stats(40, 36, 1)), &[], &r);
    assert_eq!(strong.tier, Tier::Strong);
    assert_eq!(strong.sample_size, Some(40));
    assert!(strong.label.contains("36 of 40"), "{}", strong.label);
    assert_eq!(
        suggest_tier(&k, Some(&f), Some(&stats(40, 28, 2)), &[], &r).tier,
        Tier::Standard
    );
    assert_eq!(
        suggest_tier(&k, Some(&f), Some(&stats(40, 10, 0)), &[], &r).tier,
        Tier::Light
    );
    // Never Frontier from measurements alone.
    assert_eq!(
        suggest_tier(&k, Some(&f), Some(&stats(500, 500, 0)), &[], &r).tier,
        Tier::Strong
    );
}

#[test]
fn a_small_sample_does_not_count_but_is_shown() {
    let k = key("p", "m");
    let s = suggest_tier(
        &k,
        None,
        Some(&stats(5, 5, 0)),
        &[],
        &SuggestRules::default(),
    );
    assert_eq!(s.tier, Tier::Unrated);
    assert_eq!(s.sample_size, None);
    assert!(s.label.contains("only 5 reviewed tasks"), "{}", s.label);
}

#[test]
fn capabilities_suggest_at_most_standard() {
    let k = key("p", "m");
    let s = suggest_tier(&k, Some(&facts()), None, &[], &SuggestRules::default());
    assert_eq!(s.tier, Tier::Standard);
    assert!(
        s.label.contains("catalogue reports tool use"),
        "{}",
        s.label
    );
    let mut f = facts();
    f.capabilities.reasoning = Support::Unknown;
    assert_eq!(
        suggest_tier(&k, Some(&f), None, &[], &SuggestRules::default()).tier,
        Tier::Unrated
    );
}

#[test]
fn reported_limits_cap_at_light() {
    let k = key("p", "m");
    let mut f = facts();
    f.capabilities.tools = Support::No;
    let s = suggest_tier(
        &k,
        Some(&f),
        Some(&stats(40, 40, 0)),
        &[],
        &SuggestRules::default(),
    );
    assert_eq!(s.tier, Tier::Light);
    assert!(s.label.contains("no tool use"), "{}", s.label);
    let mut f = facts();
    f.context_window = Some(8_000);
    assert_eq!(
        suggest_tier(&k, Some(&f), None, &[], &SuggestRules::default()).tier,
        Tier::Light
    );
}

#[test]
fn family_hints_are_marked_as_starting_guesses() {
    let hints = vec![
        FamilyHint {
            provider: None,
            model_prefix: "fam-".into(),
            tier: Tier::Standard,
            note: String::new(),
        },
        FamilyHint {
            provider: Some("p".into()),
            model_prefix: "fam-pro".into(),
            tier: Tier::Frontier,
            note: "my guess".into(),
        },
    ];
    let s = suggest_tier(
        &key("p", "fam-pro-2"),
        None,
        None,
        &hints,
        &SuggestRules::default(),
    );
    assert_eq!(s.tier, Tier::Frontier);
    assert!(s.starting_guess);
    assert!(
        s.label.contains("starting guess, owner can change"),
        "{}",
        s.label
    );
    let other = suggest_tier(
        &key("q", "fam-pro-2"),
        None,
        None,
        &hints,
        &SuggestRules::default(),
    );
    assert_eq!(other.tier, Tier::Standard);
    // Measured results outweigh a hint.
    let measured = suggest_tier(
        &key("p", "fam-pro-2"),
        None,
        Some(&stats(40, 10, 0)),
        &hints,
        &SuggestRules::default(),
    );
    assert_eq!(measured.tier, Tier::Light);
    assert!(!measured.starting_guess);
}

#[test]
fn rules_validate() {
    SuggestRules::default().validate().unwrap();
    let bad = SuggestRules {
        strong_acceptance: 0.5,
        standard_acceptance: 0.7,
        ..SuggestRules::default()
    };
    assert!(bad.validate().is_err());
    let bad = SuggestRules {
        min_reviews: 0,
        ..SuggestRules::default()
    };
    assert!(bad.validate().is_err());
}
