//! Hard filters: capabilities, cost caps, health, limits, exclusions.

use super::*;

#[test]
fn a_vision_request_is_never_routed_to_a_model_without_vision() {
    let a = account(ProviderKind::Custom, "A");
    let blind = with_vision(model(&a, "blind"), Support::No);
    let sees = with_vision(model(&a, "sees"), Support::Yes);
    let maybe = with_vision(model(&a, "maybe"), Support::Unknown);
    let snap = snapshot(vec![a], vec![blind, maybe, sees]);

    let sel = select(&vision_request(), &snap);
    assert_eq!(
        ids(&sel),
        vec!["sees", "maybe"],
        "confirmed support first, unknown allowed after it"
    );
    assert_eq!(
        reason_of(&sel, "blind"),
        &ExclusionReason::MissingCapability {
            capability: Capability::Vision
        }
    );
    assert!(sel.candidates[0].capability_certain && !sel.candidates[1].capability_certain);

    // The same models are all fine for a text request.
    assert_eq!(select(&text_request(), &snap).candidates.len(), 3);
}

#[test]
fn unknown_capability_ranks_below_confirmed_even_when_otherwise_better() {
    let a = account(ProviderKind::Custom, "A");
    let sees = priced(with_vision(model(&a, "sees"), Support::Yes), 30.0, 60.0);
    let maybe = tiered(
        priced(with_vision(model(&a, "maybe"), Support::Unknown), 0.0, 0.0),
        3,
    );
    let snap = snapshot(vec![a], vec![maybe, sees]);
    let mut req = vision_request().with_objective(Objective::Cheapest);
    req.preferences.preferred_models = vec!["maybe".into()];
    let sel = select(&req, &snap);
    assert_eq!(ids(&sel), vec!["sees", "maybe"]);
    assert!(
        sel.candidates[1].score > sel.candidates[0].score,
        "the ordering is by certainty, not by score"
    );
    assert!(
        sel.candidates[1]
            .reasons
            .iter()
            .any(|r| r.contains("unconfirmed"))
    );
}

#[test]
fn tools_structured_output_and_streaming_requirements_filter_models() {
    let a = account(ProviderKind::Custom, "A");
    let mut no_tools = model(&a, "no-tools");
    no_tools.info.capabilities.tools = Support::No;
    let mut no_json = model(&a, "no-json");
    no_json.info.capabilities.structured_output = Support::No;
    let mut no_stream = model(&a, "no-stream");
    no_stream.info.capabilities.streaming = Support::No;
    let snap = snapshot(vec![a], vec![no_tools, no_json, no_stream]);

    let mut req = text_request();
    req.chat.tools.push(aai_gateway::ToolSpec {
        name: "t".into(),
        description: String::new(),
        input_schema: serde_json::json!({}),
    });
    req.chat.json_schema = Some(serde_json::json!({"type": "object"}));
    let sel = select_candidates(&req, true, &snap, &SelectionConfig::default());
    assert!(sel.candidates.is_empty());
    assert_eq!(
        reason_of(&sel, "no-tools"),
        &ExclusionReason::MissingCapability {
            capability: Capability::Tools
        }
    );
    assert_eq!(
        reason_of(&sel, "no-json"),
        &ExclusionReason::MissingCapability {
            capability: Capability::StructuredOutput
        }
    );
    assert_eq!(
        reason_of(&sel, "no-stream"),
        &ExclusionReason::MissingCapability {
            capability: Capability::Streaming
        }
    );
    // Without streaming the last model is fine for a plain request.
    assert_eq!(select(&text_request(), &snap).candidates.len(), 3);
}

#[test]
fn local_only_keeps_only_local_providers() {
    let cloud = account(ProviderKind::Custom, "Cloud");
    let local = account(ProviderKind::Ollama, "Local");
    let snap = snapshot(
        vec![cloud.clone(), local.clone()],
        vec![
            tiered(model(&cloud, "cloud-model"), 5),
            model(&local, "local-model"),
        ],
    );
    let mut req = text_request().with_objective(Objective::Best);
    assert_eq!(ids(&select(&req, &snap))[0], "cloud-model");
    req.preferences.local_only = true;
    let sel = select(&req, &snap);
    assert_eq!(ids(&sel), vec!["local-model"]);
    assert!(sel.candidates[0].local);
    assert_eq!(reason_of(&sel, "cloud-model"), &ExclusionReason::NotLocal);
}

#[test]
fn cost_cap_excludes_known_expensive_models_only() {
    let a = account(ProviderKind::Custom, "A");
    // The request reserves 1024 output tokens: 1024 * $1000/Mtok is about $1.02.
    let pricey = priced(model(&a, "pricey"), 0.0, 1000.0);
    let cheap = priced(model(&a, "cheap"), 0.0, 1.0);
    let unknown = model(&a, "unknown");
    let snap = snapshot(vec![a], vec![pricey, cheap, unknown]);

    let mut req = text_request();
    req.preferences.max_cost_per_request_usd = Some(0.01);
    let sel = select(&req, &snap);
    assert_eq!(ids(&sel), vec!["cheap", "unknown"]);
    assert!(
        matches!(reason_of(&sel, "pricey"), ExclusionReason::OverCostCap { cap_usd, estimated_usd } if *cap_usd == 0.01 && *estimated_usd > 1.0)
    );

    // A strict user can refuse models whose price cannot be checked against the cap.
    req.preferences.require_known_pricing = true;
    let sel = select(&req, &snap);
    assert_eq!(ids(&sel), vec!["cheap"]);
    assert_eq!(reason_of(&sel, "unknown"), &ExclusionReason::UnknownPricing);
}

#[test]
fn unknown_price_is_not_treated_as_free() {
    let a = account(ProviderKind::Custom, "A");
    let free = priced(model(&a, "free"), 0.0, 0.0);
    let cheap = priced(model(&a, "cheap"), 0.1, 0.2);
    let pricey = priced(model(&a, "pricey"), 50.0, 100.0);
    let unknown = model(&a, "unknown");
    let snap = snapshot(vec![a], vec![unknown, pricey, cheap, free]);

    let sel = select(&text_request().with_objective(Objective::Cheapest), &snap);
    assert_eq!(ids(&sel), vec!["free", "cheap", "unknown", "pricey"]);
    let by_id = |id: &str| sel.candidates.iter().find(|c| c.model_id == id).unwrap();
    assert_eq!(
        by_id("unknown").estimated_cost_usd,
        None,
        "an unknown price is reported as unknown, not zero"
    );
    assert_eq!(by_id("free").estimated_cost_usd, Some(0.0));
    assert!(by_id("unknown").breakdown.cost < by_id("free").breakdown.cost);
    assert!(by_id("unknown").breakdown.cost < by_id("cheap").breakdown.cost);
    assert!(
        by_id("unknown")
            .reasons
            .iter()
            .any(|r| r.contains("not assumed to be free"))
    );
}

#[test]
fn disabled_and_unavailable_models_and_disabled_accounts_are_excluded() {
    let a = account(ProviderKind::Custom, "A");
    let mut off = account(ProviderKind::Custom, "Off");
    off.enabled = false;
    let mut disabled = model(&a, "disabled");
    disabled.overrides.disabled = true;
    let mut gone = model(&a, "gone");
    gone.available = false;
    let orphan_account = account(ProviderKind::Custom, "Deleted");
    let snap = snapshot(
        vec![a.clone(), off.clone()],
        vec![
            disabled,
            gone,
            model(&off, "on-disabled-account"),
            model(&orphan_account, "orphan"),
            model(&a, "ok"),
        ],
    );
    let sel = select(&text_request(), &snap);
    assert_eq!(ids(&sel), vec!["ok"]);
    assert_eq!(reason_of(&sel, "disabled"), &ExclusionReason::ModelDisabled);
    assert_eq!(reason_of(&sel, "gone"), &ExclusionReason::ModelUnavailable);
    assert_eq!(
        reason_of(&sel, "on-disabled-account"),
        &ExclusionReason::AccountDisabled
    );
    assert_eq!(reason_of(&sel, "orphan"), &ExclusionReason::AccountMissing);
}

#[test]
fn an_account_in_cooldown_is_skipped_until_the_cooldown_expires() {
    let mut a = account(ProviderKind::Custom, "A");
    let until = aai_core::now() + Duration::minutes(30);
    a.health = AccountHealth {
        status: HealthStatus::Unavailable,
        unavailable_until: Some(until),
        ..Default::default()
    };
    let b = account(ProviderKind::Custom, "B");
    let mut snap = snapshot(
        vec![a.clone(), b.clone()],
        vec![model(&a, "on-a"), model(&b, "on-b")],
    );

    let sel = select(&text_request(), &snap);
    assert_eq!(ids(&sel), vec!["on-b"]);
    assert_eq!(
        reason_of(&sel, "on-a"),
        &ExclusionReason::AccountCoolingDown { until }
    );

    snap.now = until + Duration::seconds(1);
    let sel = select(&text_request(), &snap);
    assert_eq!(
        sel.candidates.len(),
        2,
        "usable again once the cooldown has lapsed"
    );
    assert_eq!(
        ids(&sel)[0],
        "on-b",
        "an account fresh out of cooldown ranks below a healthy one"
    );
}

#[test]
fn monthly_spend_limit_excludes_the_account_once_reached() {
    let mut a = account(ProviderKind::Custom, "A");
    a.monthly_limit_usd = Some(20.0);
    let mut snap = snapshot(vec![a.clone()], vec![model(&a, "m")]);
    snap.month_spend_usd.insert(a.id, 19.99);
    assert_eq!(select(&text_request(), &snap).candidates.len(), 1);
    snap.month_spend_usd.insert(a.id, 20.0);
    let sel = select(&text_request(), &snap);
    assert!(sel.candidates.is_empty());
    assert_eq!(
        reason_of(&sel, "m"),
        &ExclusionReason::MonthlyLimitReached {
            limit_usd: 20.0,
            spent_usd: 20.0
        }
    );
}

#[test]
fn user_exclusions_and_account_groups_are_honoured() {
    let mut work = account(ProviderKind::Custom, "Work");
    work.account_group = Some("work".into());
    let personal = account(ProviderKind::Custom, "Personal");
    let local = account(ProviderKind::Ollama, "Local");
    let snap = snapshot(
        vec![work.clone(), personal.clone(), local.clone()],
        vec![
            model(&work, "w1"),
            model(&work, "w2"),
            model(&personal, "p1"),
            model(&local, "l1"),
        ],
    );

    let mut req = text_request();
    req.preferences = ModelPreferences {
        excluded_providers: vec![ProviderKind::Ollama],
        excluded_accounts: vec![personal.id],
        excluded_models: vec!["w2".into()],
        ..Default::default()
    };
    let sel = select(&req, &snap);
    assert_eq!(ids(&sel), vec!["w1"]);
    assert_eq!(
        reason_of(&sel, "l1"),
        &ExclusionReason::ProviderExcluded {
            provider: ProviderKind::Ollama
        }
    );
    assert_eq!(reason_of(&sel, "p1"), &ExclusionReason::AccountExcluded);
    assert_eq!(reason_of(&sel, "w2"), &ExclusionReason::ModelExcluded);

    let mut req = text_request();
    req.preferences.account_group = Some("work".into());
    let sel = select(&req, &snap);
    assert_eq!(sel.candidates.len(), 2);
    assert!(sel.candidates.iter().all(|c| c.account_id == work.id));
    assert_eq!(
        reason_of(&sel, "p1"),
        &ExclusionReason::WrongAccountGroup {
            required: "work".into()
        }
    );
}

#[test]
fn max_tier_excludes_models_rated_above_it() {
    let a = account(ProviderKind::Custom, "A");
    let snap = snapshot(
        vec![a.clone()],
        vec![
            tiered(model(&a, "t5"), 5),
            tiered(model(&a, "t3"), 3),
            model(&a, "unrated"),
        ],
    );
    let mut req = text_request();
    req.preferences.max_tier = Some(3);
    let sel = select(&req, &snap);
    assert_eq!(ids(&sel), vec!["t3", "unrated"]);
    assert_eq!(
        reason_of(&sel, "t5"),
        &ExclusionReason::TierAboveMax { tier: 5, max: 3 }
    );
}
