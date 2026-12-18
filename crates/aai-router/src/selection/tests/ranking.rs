//! Scoring and ordering.

use super::*;

#[test]
fn tier_is_matched_to_complexity_using_only_user_assigned_tiers() {
    let a = account(ProviderKind::Custom, "A");
    let snap = snapshot(
        vec![a.clone()],
        vec![
            tiered(model(&a, "light"), 1),
            tiered(model(&a, "strong"), 4),
            model(&a, "unrated"),
        ],
    );
    let complex = select(&text_request().with_complexity(Complexity::Complex), &snap);
    assert_eq!(ids(&complex), vec!["strong", "unrated", "light"]);
    let trivial = select(&text_request().with_complexity(Complexity::Trivial), &snap);
    assert_eq!(ids(&trivial)[0], "light");
    let unrated = complex
        .candidates
        .iter()
        .find(|c| c.model_id == "unrated")
        .unwrap();
    assert_eq!(unrated.breakdown.tier_fit, scoring::NEUTRAL);
    assert!(unrated.reasons.iter().any(|r| r.contains("no tier set")));
}

#[test]
fn model_names_carry_no_weight() {
    // Two models identical in everything but an impressive-sounding name.
    let a = account(ProviderKind::Custom, "A");
    let snap = snapshot(
        vec![a.clone()],
        vec![model(&a, "ultra-frontier-max-9000"), model(&a, "aaa-basic")],
    );
    let sel = select(
        &text_request()
            .with_objective(Objective::Best)
            .with_complexity(Complexity::Frontier),
        &snap,
    );
    assert_eq!(sel.candidates[0].score, sel.candidates[1].score);
    assert_eq!(
        ids(&sel),
        vec!["aaa-basic", "ultra-frontier-max-9000"],
        "ties break on id, alphabetically"
    );
}

#[test]
fn history_influences_ranking_only_past_the_sample_threshold() {
    let a = account(ProviderKind::Custom, "A");
    let (steady, flaky) = (model(&a, "a-steady"), model(&a, "b-flaky"));
    let mut snap = snapshot(vec![a.clone()], vec![steady.clone(), flaky.clone()]);
    let cfg = SelectionConfig::default();
    let baseline = select(&text_request(), &snap);
    assert_eq!(baseline.candidates[0].score, baseline.candidates[1].score);

    // Below the threshold: one model failing every time changes nothing.
    snap.stats = vec![
        stats_row(&steady, "research", cfg.min_samples - 1, 0, 100),
        stats_row(
            &flaky,
            "research",
            cfg.min_samples - 1,
            cfg.min_samples - 1,
            100,
        ),
    ];
    let below = select(&text_request(), &snap);
    assert_eq!(ids(&below), ids(&baseline));
    assert_eq!(below.candidates[0].score, baseline.candidates[0].score);
    assert_eq!(below.candidates[0].breakdown.reliability, scoring::NEUTRAL);
    assert!(
        below.candidates[0]
            .reasons
            .iter()
            .any(|r| r.contains("history not used yet"))
    );

    // At the threshold the measured difference decides.
    snap.stats = vec![
        stats_row(&steady, "research", cfg.min_samples, 0, 100),
        stats_row(&flaky, "research", cfg.min_samples, cfg.min_samples, 100),
    ];
    let at = select(&text_request(), &snap);
    assert_eq!(ids(&at), vec!["b-flaky", "a-steady"]);
    assert!(at.candidates[0].breakdown.reliability > scoring::NEUTRAL);
    assert!(at.candidates[1].breakdown.reliability < scoring::NEUTRAL);
}

#[test]
fn history_is_kept_per_task_kind() {
    let a = account(ProviderKind::Custom, "A");
    let (m1, m2) = (model(&a, "m1"), model(&a, "m2"));
    let mut snap = snapshot(vec![a.clone()], vec![m1.clone(), m2.clone()]);
    // m2 is proven at coding; that says nothing about research.
    snap.stats = vec![stats_row(&m2, "coding", 100, 100, 100)];
    assert_eq!(ids(&select(&text_request(), &snap)), vec!["m1", "m2"]);
    let mut coding = text_request();
    coding.task_kind = " Coding ".into();
    assert_eq!(ids(&select(&coding, &snap)), vec!["m2", "m1"]);
}

#[test]
fn smoothing_stops_a_short_perfect_streak_from_beating_a_long_good_record() {
    let a = account(ProviderKind::Custom, "A");
    let (veteran, newcomer) = (model(&a, "veteran"), model(&a, "newcomer"));
    let mut snap = snapshot(vec![a.clone()], vec![veteran.clone(), newcomer.clone()]);
    snap.stats = vec![
        stats_row(&veteran, "research", 400, 388, 100),
        stats_row(&newcomer, "research", 5, 5, 100),
    ];
    assert_eq!(
        ids(&select(&text_request(), &snap)),
        vec!["veteran", "newcomer"]
    );
}

#[test]
fn fastest_objective_follows_measured_latency() {
    let a = account(ProviderKind::Custom, "A");
    let (slow, quick, unmeasured) = (
        model(&a, "a-slow"),
        model(&a, "b-quick"),
        model(&a, "c-unmeasured"),
    );
    let mut snap = snapshot(
        vec![a.clone()],
        vec![slow.clone(), quick.clone(), unmeasured],
    );
    snap.stats = vec![
        stats_row(&slow, "research", 20, 20, 4_000),
        stats_row(&quick, "research", 20, 20, 400),
    ];
    let sel = select(&text_request().with_objective(Objective::Fastest), &snap);
    assert_eq!(ids(&sel), vec!["b-quick", "c-unmeasured", "a-slow"]);
    assert_eq!(sel.candidates[0].breakdown.speed, 1.0);
    assert_eq!(
        sel.candidates[1].breakdown.speed,
        scoring::NEUTRAL,
        "an unmeasured model is neither fast nor slow"
    );
    assert!((sel.candidates[2].breakdown.speed - 0.1).abs() < 1e-9);
}

#[test]
fn account_priority_strengths_health_and_preference_shift_the_ranking() {
    let mut first = account(ProviderKind::Custom, "First");
    first.priority = 1;
    let second = account(ProviderKind::Custom, "Second");
    let base = |snap: &Snapshot, req: &RoutingRequest| {
        ids(&select(req, snap))
            .into_iter()
            .map(str::to_string)
            .collect::<Vec<_>>()
    };

    // Priority: lower number wins when all else is equal.
    let snap = snapshot(
        vec![second.clone(), first.clone()],
        vec![model(&second, "s"), model(&first, "f")],
    );
    assert_eq!(base(&snap, &text_request()), vec!["f", "s"]);

    // Strength hints matching the task kind outweigh priority.
    let mut strong = model(&second, "s");
    strong.overrides.strengths = vec!["research".into()];
    let snap = snapshot(
        vec![second.clone(), first.clone()],
        vec![strong, model(&first, "f")],
    );
    let sel = select(&text_request(), &snap);
    assert_eq!(ids(&sel), vec!["s", "f"]);
    assert!(
        sel.candidates[0]
            .reasons
            .iter()
            .any(|r| r.contains("strong at"))
    );

    // A degraded account is penalised.
    let mut degraded = first.clone();
    degraded.health.status = HealthStatus::Degraded;
    let snap = snapshot(
        vec![second.clone(), degraded.clone()],
        vec![model(&second, "s"), model(&degraded, "f")],
    );
    let sel = select(&text_request(), &snap);
    let f = sel.candidates.iter().find(|c| c.model_id == "f").unwrap();
    assert!(f.breakdown.health < 0.5);
    assert!(f.reasons.iter().any(|r| r.contains("transient failures")));

    // A user-preferred model is boosted past a better-priority account.
    let snap = snapshot(
        vec![second.clone(), first.clone()],
        vec![model(&second, "s"), model(&first, "f")],
    );
    let mut req = text_request();
    req.preferences.preferred_models = vec!["s".into()];
    assert_eq!(base(&snap, &req), vec!["s", "f"]);
}

#[test]
fn an_accounts_default_model_is_preferred_among_its_models() {
    let mut a = account(ProviderKind::Custom, "A");
    a.default_model = Some("m-default".into());
    let snap = snapshot(
        vec![a.clone()],
        vec![
            model(&a, "a-other"),
            model(&a, "m-default"),
            model(&a, "z-other"),
        ],
    );
    let sel = select(&text_request(), &snap);
    assert_eq!(ids(&sel), vec!["m-default", "a-other", "z-other"]);
    assert_eq!(
        sel.candidates[0].breakdown.preferred,
        scoring::ACCOUNT_DEFAULT_SCORE
    );
    assert!(
        sel.candidates[0]
            .reasons
            .iter()
            .any(|r| r.contains("default model"))
    );

    // A model the request itself prefers outranks the account default.
    let mut req = text_request();
    req.preferences.preferred_models = vec!["z-other".into()];
    assert_eq!(ids(&select(&req, &snap))[0], "z-other");
}

#[test]
fn a_pinned_model_is_forced_first_but_fallbacks_remain() {
    let a = account(ProviderKind::Custom, "A");
    let b = account(ProviderKind::Custom, "B");
    let snap = snapshot(
        vec![a.clone(), b.clone()],
        vec![
            tiered(model(&a, "great"), 4),
            tiered(model(&a, "weak"), 1),
            tiered(model(&b, "weak"), 1),
        ],
    );
    let mut req = text_request().with_complexity(Complexity::Complex);
    assert_eq!(ids(&select(&req, &snap))[0], "great");

    req.preferences.pinned_model = Some("weak".into());
    req.preferences.pinned_account = Some(b.id);
    let sel = select(&req, &snap);
    assert_eq!(
        (
            sel.candidates[0].account_id,
            sel.candidates[0].model_id.as_str()
        ),
        (b.id, "weak")
    );
    assert!(sel.candidates[0].pinned);
    assert!(
        sel.candidates[0].score < sel.candidates[1].score,
        "the pin overrides the score"
    );
    assert_eq!(
        sel.candidates.iter().filter(|c| c.pinned).count(),
        1,
        "the same model id on another account is not pinned"
    );
    assert_eq!(sel.candidates.len(), 3);

    // A pin never overrides a hard filter.
    req.preferences.excluded_accounts = vec![b.id];
    let sel = select(&req, &snap);
    assert!(sel.candidates.iter().all(|c| !c.pinned));
}

#[test]
fn selection_is_deterministic_and_scores_are_in_unit_range() {
    let a = account(ProviderKind::Custom, "A");
    let b = account(ProviderKind::Ollama, "B");
    let models = vec![
        priced(tiered(model(&a, "m1"), 2), 1.0, 2.0),
        model(&a, "m2"),
        priced(model(&b, "m3"), 0.0, 0.0),
        tiered(model(&b, "m4"), 5),
    ];
    let snap = snapshot(vec![a, b], models);
    for objective in [
        Objective::Cheapest,
        Objective::Balanced,
        Objective::Best,
        Objective::Fastest,
    ] {
        let req = text_request().with_objective(objective);
        let first = select(&req, &snap);
        assert_eq!(first, select(&req, &snap));
        for c in &first.candidates {
            assert!((0.0..=1.0).contains(&c.score), "{objective:?} {}", c.score);
            assert_eq!(c.score, c.breakdown.total);
            assert!(!c.reasons.is_empty());
        }
    }
}
