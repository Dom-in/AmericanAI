//! Unit tests for candidate selection. Everything is built in memory: no
//! database, no gateway, no clock.

use super::*;
use crate::request::{Complexity, ModelPreferences, Objective};
use aai_gateway::{
    AccountHealth, AuthMethod, Capabilities, ChatRequest, ContentPart, InfoSource, Message,
    ModelInfo, ModelOverrides, Role,
};
use chrono::Duration;

fn account(provider: ProviderKind, name: &str) -> ProviderAccount {
    let now = aai_core::now();
    ProviderAccount {
        id: AccountId::new(),
        provider,
        display_name: name.to_string(),
        auth_method: AuthMethod::None,
        base_url: None,
        has_secret: false,
        account_group: None,
        priority: 100,
        enabled: true,
        monthly_limit_usd: None,
        default_model: None,
        health: AccountHealth {
            status: HealthStatus::Healthy,
            ..Default::default()
        },
        created_at: now,
        updated_at: now,
    }
}

fn model(account: &ProviderAccount, id: &str) -> RegisteredModel {
    RegisteredModel {
        account_id: account.id,
        info: ModelInfo::basic(id),
        overrides: ModelOverrides::default(),
        available: true,
        discovered_at: aai_core::now(),
        last_verified_at: None,
    }
}

fn priced(mut m: RegisteredModel, input: f64, output: f64) -> RegisteredModel {
    m.info.pricing = Some(Pricing {
        input_per_mtok: input,
        output_per_mtok: output,
        source: InfoSource::Provider,
    });
    m
}

fn tiered(mut m: RegisteredModel, tier: u8) -> RegisteredModel {
    m.overrides.tier = Some(tier);
    m
}

fn with_vision(mut m: RegisteredModel, vision: Support) -> RegisteredModel {
    m.info.capabilities = Capabilities {
        vision,
        ..Default::default()
    };
    m
}

fn with_window(mut m: RegisteredModel, window: u32) -> RegisteredModel {
    m.info.context_window = Some(window);
    m
}

fn snapshot(accounts: Vec<ProviderAccount>, models: Vec<RegisteredModel>) -> Snapshot {
    Snapshot {
        accounts,
        models,
        stats: vec![],
        month_spend_usd: HashMap::new(),
        now: aai_core::now(),
    }
}

fn text_request() -> RoutingRequest {
    RoutingRequest::new(
        ChatRequest {
            messages: vec![Message::user("summarise the report")],
            ..Default::default()
        },
        "research",
    )
}

fn vision_request() -> RoutingRequest {
    let image = Message {
        role: Role::User,
        content: vec![ContentPart::Image {
            media_type: "image/png".into(),
            data: "AAAA".into(),
        }],
    };
    RoutingRequest::new(
        ChatRequest {
            messages: vec![Message::user("what is this?"), image],
            ..Default::default()
        },
        "vision_qa",
    )
}

fn stats_row(
    m: &RegisteredModel,
    kind: &str,
    requests: u64,
    successes: u64,
    avg_latency_ms: u64,
) -> ModelStats {
    ModelStats {
        account_id: m.account_id,
        model_id: m.info.model_id.clone(),
        task_kind: kind.to_string(),
        requests,
        successes,
        total_latency_ms: successes * avg_latency_ms,
        input_tokens: 0,
        output_tokens: 0,
        known_cost_usd: 0.0,
        verified_passes: 0,
        verified_failures: 0,
        updated_at: aai_core::now(),
    }
}

fn select(req: &RoutingRequest, snap: &Snapshot) -> Selection {
    select_candidates(req, false, snap, &SelectionConfig::default())
}

fn ids(sel: &Selection) -> Vec<&str> {
    sel.candidates.iter().map(|c| c.model_id.as_str()).collect()
}

fn reason_of<'a>(sel: &'a Selection, model_id: &str) -> &'a ExclusionReason {
    &sel.exclusions
        .iter()
        .find(|e| e.model_id == model_id)
        .unwrap_or_else(|| panic!("{model_id} was not excluded"))
        .reason
}

// ---- hard filters -------------------------------------------------------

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

// ---- context window -----------------------------------------------------

fn long_request() -> RoutingRequest {
    let mut messages = vec![Message::user("instructions")];
    for i in 0..40 {
        messages.push(Message::assistant(format!("{i} {}", "x".repeat(400))));
    }
    messages.push(Message::user("latest question"));
    RoutingRequest::new(
        ChatRequest {
            messages,
            max_tokens: Some(100),
            ..Default::default()
        },
        "research",
    )
}

#[test]
fn a_known_window_must_hold_the_request_or_a_trimmed_version_of_it() {
    let a = account(ProviderKind::Custom, "A");
    let req = long_request();
    let needed = req.requirements(false).min_context_tokens;
    assert!(needed > 4_000);
    let snap = snapshot(
        vec![a.clone()],
        vec![
            with_window(model(&a, "big"), needed),
            with_window(model(&a, "medium"), needed / 2),
            with_window(model(&a, "tiny"), 110),
            model(&a, "unknown-window"),
        ],
    );

    let sel = select(&req, &snap);
    // "medium" can serve a trimmed conversation, so it stays - but last.
    assert_eq!(ids(&sel).last(), Some(&"medium"));
    let medium = sel.candidates.last().unwrap();
    assert!(medium.needs_context_fitting);
    assert!(medium.reasons.iter().any(|r| r.contains("trimmed")));
    assert!(
        sel.candidates
            .iter()
            .filter(|c| c.model_id != "medium")
            .all(|c| !c.needs_context_fitting)
    );
    assert_eq!(sel.candidates.len(), 3, "an unknown window is allowed");
    // "tiny" cannot even hold the instructions plus the latest turn.
    assert_eq!(
        reason_of(&sel, "tiny"),
        &ExclusionReason::ContextTooSmall {
            window: 110,
            needed
        }
    );

    // With fitting disallowed the medium model is excluded as well.
    let mut strict = req.clone();
    strict.allow_context_fitting = false;
    let sel = select(&strict, &snap);
    assert_eq!(sel.candidates.len(), 2);
    assert!(matches!(
        reason_of(&sel, "medium"),
        ExclusionReason::ContextTooSmall { .. }
    ));

    // An explicit minimum window cannot be satisfied by trimming.
    let mut explicit = req.clone();
    explicit.min_context_tokens = Some(needed);
    let sel = select(&explicit, &snap);
    assert!(matches!(
        reason_of(&sel, "medium"),
        ExclusionReason::ContextTooSmall { .. }
    ));
}

// ---- scoring and ordering ----------------------------------------------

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

// ---- no route -----------------------------------------------------------

#[test]
fn no_route_explains_which_filters_removed_everything() {
    let a = account(ProviderKind::Custom, "A");
    let mut cooling = account(ProviderKind::Custom, "Cooling");
    let until = chrono::DateTime::parse_from_rfc3339("2030-01-01T14:32:10Z")
        .unwrap()
        .with_timezone(&Utc);
    cooling.health = AccountHealth {
        status: HealthStatus::Unavailable,
        unavailable_until: Some(until),
        ..Default::default()
    };
    let blind = |id: &str| with_vision(model(&a, id), Support::No);
    let seeing = |id: &str| with_vision(model(&cooling, id), Support::Yes);
    let mut snap = snapshot(
        vec![a.clone(), cooling.clone()],
        vec![
            blind("b1"),
            seeing("c1"),
            blind("b2"),
            seeing("c2"),
            blind("b3"),
        ],
    );
    snap.now = until - Duration::minutes(5);

    let err = select(&vision_request(), &snap)
        .into_candidates()
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "no model can serve this request: 3 models excluded: no vision support; 2 excluded: account in cooldown until 14:32 UTC"
    );
    assert_eq!(
        err.reason_counts(),
        vec![
            ("no vision support".to_string(), 3),
            ("account in cooldown until 14:32 UTC".to_string(), 2)
        ]
    );
    assert_eq!(err.exclusions.len(), 5);
    assert_eq!(err.exclusions[1].account_name, "Cooling");
}

#[test]
fn no_route_with_an_empty_registry_says_so() {
    let err = select(&text_request(), &snapshot(vec![], vec![]))
        .into_candidates()
        .unwrap_err();
    assert!(
        err.to_string().contains("no models are registered"),
        "{err}"
    );
    let one = NoRoute {
        exclusions: vec![Exclusion {
            account_id: AccountId::new(),
            model_id: "m".into(),
            account_name: "A".into(),
            reason: ExclusionReason::ModelDisabled,
        }],
    };
    assert_eq!(
        one.to_string(),
        "no model can serve this request: 1 model excluded: model disabled by user"
    );
}

#[test]
fn permanent_reasons_are_reported_before_temporary_ones() {
    let mut cooling = account(ProviderKind::Custom, "Cooling");
    cooling.health.unavailable_until = Some(aai_core::now() + Duration::hours(1));
    let snap = snapshot(
        vec![cooling.clone()],
        vec![with_vision(model(&cooling, "blind"), Support::No)],
    );
    let sel = select(&vision_request(), &snap);
    assert_eq!(
        reason_of(&sel, "blind"),
        &ExclusionReason::MissingCapability {
            capability: Capability::Vision
        },
        "waiting for the cooldown would not help"
    );
}
