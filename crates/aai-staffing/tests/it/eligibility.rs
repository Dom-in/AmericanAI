use crate::common::*;
use aai_core::id::EmployeeId;
use aai_staffing::{
    Eligibility, Position, Price, Requirements, RouteDecision, Support, Tier, UnratedOverride,
    eligible, filter_candidates,
};
use chrono::Utc;

fn codes(e: &Eligibility) -> Vec<String> {
    e.reasons().iter().map(|r| r.code.clone()).collect()
}

#[test]
fn a_boss_never_gets_an_unrated_or_light_model() {
    let light = model("p", "small", Price::paid(0.1, 0.1));
    let unrated = model("q", "new", Price::paid(1.0, 1.0));
    let tiers = book(&[(&light.facts.key, Tier::Light)]);
    let reqs = Requirements::default();
    for pos in [Position::Ceo, Position::Director, Position::Manager] {
        let s = subject(pos);
        for m in [&light, &unrated] {
            let e = eligible(&s, &m.facts.key, Some(&m.facts), &tiers, &reqs, &[]);
            assert!(!e.is_eligible(), "{pos} must not get {}", m.facts.key);
        }
        let e = eligible(
            &s,
            &unrated.facts.key,
            Some(&unrated.facts),
            &tiers,
            &reqs,
            &[],
        );
        assert_eq!(codes(&e), ["unrated_boss"]);
        let e = eligible(&s, &light.facts.key, Some(&light.facts), &tiers, &reqs, &[]);
        assert_eq!(codes(&e), ["tier_too_low"]);
    }
}

#[test]
fn position_minimums() {
    let reqs = Requirements::default();
    let m = model("p", "m", Price::paid(1.0, 1.0));
    let cases = [
        (Position::Ceo, Tier::Frontier, true),
        (Position::Ceo, Tier::Strong, false),
        (Position::Director, Tier::Strong, true),
        (Position::Director, Tier::Standard, false),
        (Position::Manager, Tier::Standard, true),
        (Position::Manager, Tier::Light, false),
        (Position::Specialist, Tier::Light, true),
        (Position::Specialist, Tier::Unrated, true),
    ];
    for (pos, tier, ok) in cases {
        let tiers = book(&[(&m.facts.key, tier)]);
        let e = eligible(
            &subject(pos),
            &m.facts.key,
            Some(&m.facts),
            &tiers,
            &reqs,
            &[],
        );
        assert_eq!(e.is_eligible(), ok, "{pos} with {tier}");
    }
}

#[test]
fn ceo_takes_strong_only_when_the_owner_allows_it() {
    let m = model("p", "m", Price::paid(1.0, 1.0));
    let tiers = book(&[(&m.facts.key, Tier::Strong)]);
    let ceo = subject(Position::Ceo);
    let strict = Requirements::default();
    assert!(!eligible(&ceo, &m.facts.key, Some(&m.facts), &tiers, &strict, &[]).is_eligible());
    let allowed = Requirements {
        ceo_accepts_strong: true,
        ..Requirements::default()
    };
    assert!(eligible(&ceo, &m.facts.key, Some(&m.facts), &tiers, &allowed, &[]).is_eligible());
}

#[test]
fn override_lets_one_employee_use_one_unrated_model() {
    let m = model("p", "new", Price::paid(1.0, 1.0));
    let ceo = subject(Position::Ceo);
    let other = subject(Position::Ceo);
    let o = UnratedOverride {
        id: "o1".into(),
        employee_id: ceo.employee_id,
        model: m.facts.key.clone(),
        reason: "trial".into(),
        granted_by: "user".into(),
        session_id: "s".into(),
        granted_at: Utc::now(),
        revoked_at: None,
        revoked_by: None,
        revoke_reason: None,
        // From before overrides said what they accept: unrated only.
        accepts: Vec::new(),
    };
    let reqs = Requirements::default();
    let tiers = book(&[]);
    let e = eligible(
        &ceo,
        &m.facts.key,
        Some(&m.facts),
        &tiers,
        &reqs,
        std::slice::from_ref(&o),
    );
    assert_eq!(
        e,
        Eligibility::Eligible {
            tier: Tier::Unrated,
            via_override: true
        }
    );
    assert!(
        !eligible(
            &other,
            &m.facts.key,
            Some(&m.facts),
            &tiers,
            &reqs,
            std::slice::from_ref(&o)
        )
        .is_eligible()
    );
    // It covers only what it accepted: an old one, unrated only; not a tier
    // below the position's.
    let light = book(&[(&m.facts.key, Tier::Light)]);
    let with = |o: &UnratedOverride| {
        eligible(
            &ceo,
            &m.facts.key,
            Some(&m.facts),
            &light,
            &reqs,
            std::slice::from_ref(o),
        )
        .is_eligible()
    };
    assert!(!with(&o));
    let low = UnratedOverride {
        accepts: vec!["tier_too_low".into()],
        ..o.clone()
    };
    assert!(with(&low));
    // Accepting one warning does not accept another.
    let mut blind = m.clone();
    blind.facts.capabilities.tools = Support::No;
    let both = eligible(
        &ceo,
        &blind.facts.key,
        Some(&blind.facts),
        &light,
        &reqs,
        std::slice::from_ref(&low),
    );
    assert_eq!(codes(&both), ["tier_too_low", "no_tools"]);
    // It never makes a model usable that no connected account offers.
    let gone = eligible(
        &ceo,
        &m.facts.key,
        None,
        &tiers,
        &reqs,
        std::slice::from_ref(&o),
    );
    assert!(!gone.is_eligible());
    assert!(codes(&gone).contains(&"unknown_model".to_string()));
    // A revoked override counts for nothing.
    let revoked = UnratedOverride {
        revoked_at: Some(Utc::now()),
        ..o
    };
    assert!(
        !eligible(
            &ceo,
            &m.facts.key,
            Some(&m.facts),
            &tiers,
            &reqs,
            &[revoked]
        )
        .is_eligible()
    );
}

#[test]
fn only_the_listed_advice_can_be_accepted() {
    let advice = |code: &str| aai_staffing::IneligibleReason {
        code: code.into(),
        message: String::new(),
    };
    for code in aai_staffing::ADVICE_CODES {
        assert!(advice(code).is_advice(), "{code}");
    }
    // Anything else, including a reason added later, is not advice.
    for code in [
        "unknown_model",
        "unknown_employee",
        "company_policy",
        "provider_blocked",
        "",
    ] {
        assert!(!advice(code).is_advice(), "{code}");
    }
    let o = UnratedOverride {
        id: "o".into(),
        employee_id: EmployeeId::new(),
        model: crate::common::key("p", "m"),
        reason: "r".into(),
        granted_by: "u".into(),
        session_id: "s".into(),
        granted_at: Utc::now(),
        revoked_at: None,
        revoked_by: None,
        revoke_reason: None,
        accepts: vec!["company_policy".into()],
    };
    assert!(
        !o.covers(&advice("company_policy")),
        "never more than advice"
    );
}

#[test]
fn capabilities_must_be_reported_not_assumed() {
    let mut m = model("p", "m", Price::paid(1.0, 1.0));
    m.facts.capabilities.tools = Support::Unknown;
    m.facts.capabilities.structured_output = Support::No;
    m.facts.context_window = None;
    let tiers = book(&[(&m.facts.key, Tier::Frontier)]);
    let e = eligible(
        &subject(Position::Ceo),
        &m.facts.key,
        Some(&m.facts),
        &tiers,
        &Requirements::default(),
        &[],
    );
    assert_eq!(
        codes(&e),
        ["no_tools", "no_structured_output", "context_too_small"]
    );
    // A specialist without tools does not need tool support.
    let mut s = subject(Position::Specialist);
    s.uses_tools = false;
    assert!(
        eligible(
            &s,
            &m.facts.key,
            Some(&m.facts),
            &tiers,
            &Requirements::default(),
            &[]
        )
        .is_eligible()
    );
    s.needs_vision = true;
    m.facts.capabilities.vision = Support::No;
    let e = eligible(
        &s,
        &m.facts.key,
        Some(&m.facts),
        &tiers,
        &Requirements::default(),
        &[],
    );
    assert_eq!(codes(&e), ["no_vision"]);
}

#[test]
fn a_model_nobody_offers_is_not_eligible() {
    let k = key("p", "gone");
    let tiers = book(&[(&k, Tier::Frontier)]);
    let e = eligible(
        &subject(Position::Specialist),
        &k,
        None,
        &tiers,
        &Requirements::default(),
        &[],
    );
    assert_eq!(codes(&e), ["unknown_model"]);
}

#[test]
fn eligibility_is_deterministic() {
    let m = model("p", "m", Price::paid(1.0, 1.0));
    let tiers = book(&[(&m.facts.key, Tier::Standard)]);
    let s = subject(Position::Director);
    let a = eligible(
        &s,
        &m.facts.key,
        Some(&m.facts),
        &tiers,
        &Requirements::default(),
        &[],
    );
    let b = eligible(
        &s,
        &m.facts.key,
        Some(&m.facts),
        &tiers,
        &Requirements::default(),
        &[],
    );
    assert_eq!(a, b);
}

#[test]
fn router_filter_waits_for_the_owner_instead_of_downgrading() {
    let strong = model("a", "big", Price::paid(3.0, 15.0));
    let light = model("b", "small", Price::paid(0.1, 0.1));
    let director = subject(Position::Director);
    let available = [strong.clone(), light.clone()];
    let snap = snapshot(
        book(&[
            (&strong.facts.key, Tier::Strong),
            (&light.facts.key, Tier::Light),
        ]),
        &available,
        &[&director],
        vec![],
    );
    let all = vec![strong.facts.key.clone(), light.facts.key.clone()];
    match filter_candidates(&snap, director.employee_id, all, |k| k.clone()) {
        RouteDecision::Use(kept) => assert_eq!(kept, vec![strong.facts.key.clone()]),
        other => panic!("expected the strong model, got {other:?}"),
    }
    // The strong model is down: only the light one is offered. Wait, not downgrade.
    let only_light = vec![light.facts.key.clone()];
    match filter_candidates(&snap, director.employee_id, only_light, |k| k.clone()) {
        RouteDecision::WaitForOwner { employee, reasons } => {
            assert_eq!(employee, director.employee_id);
            assert!(reasons[0].contains("Light"), "{reasons:?}");
        }
        other => panic!("expected to wait, got {other:?}"),
    }
    // An employee the policy does not know fails closed.
    let stranger = EmployeeId::new();
    assert!(matches!(
        filter_candidates(&snap, stranger, vec![strong.facts.key.clone()], |k| k
            .clone()),
        RouteDecision::WaitForOwner { .. }
    ));
    // Nothing offered at all: wait as well.
    assert!(matches!(
        filter_candidates::<aai_staffing::ModelKey>(&snap, director.employee_id, vec![], |k| k
            .clone()),
        RouteDecision::WaitForOwner { .. }
    ));
}

#[test]
fn eligibility_json_is_tagged() {
    let e = Eligibility::Eligible {
        tier: Tier::Strong,
        via_override: false,
    };
    assert_eq!(
        serde_json::to_value(&e).unwrap(),
        serde_json::json!({"status": "eligible", "tier": "strong", "via_override": false})
    );
}

#[test]
fn a_model_that_failed_the_tool_probe_never_fills_a_tool_position() {
    use aai_staffing::ProbeFacts;
    // The catalogue says yes (e.g. Ollama lists "tools"), the probe says no.
    let mut m = model("ollama", "qwen3:8b-q4", Price::Local);
    m.facts.probe = Some(ProbeFacts {
        tools: Some(false),
        structured_output: Some(false),
        context_passed: Some(8192),
        context_failed_at: Some(16_384),
    });
    let tiers = book(&[(&m.facts.key, Tier::Frontier)]);
    let reqs = Requirements::default();
    let e = eligible(
        &subject(Position::Specialist),
        &m.facts.key,
        Some(&m.facts),
        &tiers,
        &reqs,
        &[],
    );
    assert_eq!(codes(&e), ["failed_tool_probe"]);
    assert!(e.reasons()[0].message.contains("failed the tool-use probe"));
    let e = eligible(
        &subject(Position::Ceo),
        &m.facts.key,
        Some(&m.facts),
        &tiers,
        &reqs,
        &[],
    );
    assert_eq!(
        codes(&e),
        [
            "failed_tool_probe",
            "failed_json_probe",
            "context_too_small"
        ]
    );
    assert!(
        e.reasons()[2].message.contains("16384-token prompt"),
        "{}",
        e.reasons()[2].message
    );
    // A specialist without tools may still use it.
    let mut s = subject(Position::Specialist);
    s.uses_tools = false;
    assert!(eligible(&s, &m.facts.key, Some(&m.facts), &tiers, &reqs, &[]).is_eligible());
    // A passed probe counts even when the catalogue does not know.
    m.facts.capabilities.tools = Support::Unknown;
    m.facts.probe = Some(ProbeFacts {
        tools: Some(true),
        ..Default::default()
    });
    assert!(
        eligible(
            &subject(Position::Specialist),
            &m.facts.key,
            Some(&m.facts),
            &tiers,
            &reqs,
            &[]
        )
        .is_eligible()
    );
    // A probe whose server gave no answer leaves the catalogue's word.
    m.facts.probe = Some(ProbeFacts::default());
    let e = eligible(
        &subject(Position::Specialist),
        &m.facts.key,
        Some(&m.facts),
        &tiers,
        &reqs,
        &[],
    );
    assert_eq!(codes(&e), ["no_tools"]);
}
