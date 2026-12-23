use crate::common::*;
use aai_core::id::{AccountId, EmployeeId};
use aai_staffing::{
    Chain, ChainStep, FailureCondition, Position, Price, Requirements, StaffingSubject, Tier,
    TryStep, TryTarget, WaitStep, account_index, eligibility_report, validate_chain,
};

fn try_step(id: &str, target: TryTarget) -> ChainStep {
    ChainStep::Try(TryStep {
        id: id.into(),
        target,
        max_attempts: 2,
        on_failure: vec![FailureCondition::RateLimited, FailureCondition::ServerError],
    })
}

fn provider(p: &str, m: &str) -> TryTarget {
    TryTarget::Provider {
        provider: p.into(),
        model_id: m.into(),
    }
}

fn ask() -> ChainStep {
    ChainStep::AskOwner { id: "end".into() }
}

struct Fixture {
    director: StaffingSubject,
    account_a: AccountId,
    local_account: AccountId,
    snap: aai_staffing::PolicySnapshot,
    accounts: aai_staffing::AccountIndex,
}

fn fixture() -> Fixture {
    let account_a = AccountId::new();
    let local_account = AccountId::new();
    let available = vec![
        model_on(account_a, "a", "big", Price::paid(3.0, 15.0)),
        model("b", "other", Price::paid(1.0, 5.0)),
        model("c", "small", Price::paid(0.1, 0.1)),
        model_on(local_account, "ollama", "local", Price::Local),
    ];
    let director = subject(Position::Director);
    let tiers = book(&[
        (&available[0].facts.key, Tier::Strong),
        (&available[1].facts.key, Tier::Frontier),
        (&available[2].facts.key, Tier::Light),
        (&available[3].facts.key, Tier::Strong),
    ]);
    Fixture {
        snap: snapshot(tiers, &available, &[&director], vec![]),
        accounts: account_index(&available),
        director,
        account_a,
        local_account,
    }
}

fn problems(f: &Fixture, steps: Vec<ChainStep>) -> Vec<String> {
    let chain = Chain::new(f.director.employee_id, steps);
    validate_chain(&chain, &f.director, &f.snap, &f.accounts)
        .into_iter()
        .map(|p| p.to_string())
        .collect()
}

#[test]
fn a_good_chain_passes() {
    let f = fixture();
    let steps = vec![
        try_step(
            "s1",
            TryTarget::Account {
                account_id: f.account_a,
                model_id: "big".into(),
            },
        ),
        ChainStep::Wait(WaitStep {
            id: "w".into(),
            seconds: 30,
        }),
        try_step("s2", provider("a", "big")),
        try_step("s3", provider("b", "other")),
        try_step(
            "s4",
            TryTarget::Local {
                account_id: f.local_account,
                model_id: "local".into(),
            },
        ),
        ask(),
    ];
    assert_eq!(problems(&f, steps), Vec::<String>::new());
}

#[test]
fn rejects_empty_and_endless_chains() {
    let f = fixture();
    let p = problems(&f, vec![]);
    assert!(p.iter().any(|m| m.contains("at least one Try")), "{p:?}");
    let p = problems(&f, vec![try_step("s1", provider("b", "other"))]);
    assert!(p.iter().any(|m| m.contains("end the chain")), "{p:?}");
    let p = problems(&f, vec![ask(), try_step("s1", provider("b", "other"))]);
    assert!(p.iter().any(|m| m.contains("must be the last")), "{p:?}");
}

#[test]
fn rejects_ineligible_steps() {
    let f = fixture();
    let p = problems(&f, vec![try_step("s1", provider("c", "small")), ask()]);
    assert_eq!(p.len(), 1, "{p:?}");
    assert!(
        p[0].starts_with("step 1:") && p[0].contains("Light"),
        "{p:?}"
    );
    let p = problems(&f, vec![try_step("s1", provider("z", "unheard-of")), ask()]);
    assert!(p.iter().any(|m| m.contains("has no tier yet")), "{p:?}");
    assert!(p.iter().any(|m| m.contains("not offered")), "{p:?}");
}

#[test]
fn rejects_duplicates_and_loops() {
    let f = fixture();
    let p = problems(
        &f,
        vec![
            try_step("s1", provider("b", "other")),
            try_step("s2", provider("b", "other")),
            ask(),
        ],
    );
    assert!(
        p.iter()
            .any(|m| m.contains("same model and account as block 1")),
        "{p:?}"
    );
    let acct = TryTarget::Account {
        account_id: f.account_a,
        model_id: "big".into(),
    };
    // "Any account of a" then account A of a: loops back to a covered option.
    let p = problems(
        &f,
        vec![
            try_step("s1", provider("a", "big")),
            try_step("s2", acct.clone()),
            ask(),
        ],
    );
    assert!(p.iter().any(|m| m.contains("loops back")), "{p:?}");
    // The other way round is rotation, which is fine.
    let p = problems(
        &f,
        vec![
            try_step("s1", acct),
            try_step("s2", provider("a", "big")),
            ask(),
        ],
    );
    assert!(p.is_empty(), "{p:?}");
}

#[test]
fn rejects_bad_block_shapes() {
    let f = fixture();
    let mut bad = TryStep {
        id: "has space".into(),
        target: provider("b", "other"),
        max_attempts: 6,
        on_failure: vec![],
    };
    let p = problems(&f, vec![ChainStep::Try(bad.clone()), ask()]);
    assert_eq!(p.len(), 3, "{p:?}");
    bad.id = "ok".into();
    bad.max_attempts = 1;
    bad.on_failure = vec![FailureCondition::Network, FailureCondition::Network];
    let p = problems(&f, vec![ChainStep::Try(bad), ask()]);
    assert!(p[0].contains("listed twice"), "{p:?}");
    let wait = |s| {
        ChainStep::Wait(WaitStep {
            id: "w".into(),
            seconds: s,
        })
    };
    let p = problems(
        &f,
        vec![wait(10), try_step("s1", provider("b", "other")), ask()],
    );
    assert!(
        p.iter().any(|m| m.contains("needs a Try block before")),
        "{p:?}"
    );
    let p = problems(
        &f,
        vec![try_step("s1", provider("b", "other")), wait(0), ask()],
    );
    assert!(p.iter().any(|m| m.contains("between 1 and 3600")), "{p:?}");
    let p = problems(
        &f,
        vec![
            try_step("s1", provider("b", "other")),
            try_step("s1", provider("a", "big")),
            ask(),
        ],
    );
    assert!(
        p.iter().any(|m| m.contains("also used by block 1")),
        "{p:?}"
    );
}

#[test]
fn rejects_unknown_accounts_and_wrong_owner() {
    let f = fixture();
    let gone = TryTarget::Account {
        account_id: AccountId::new(),
        model_id: "big".into(),
    };
    let p = problems(&f, vec![try_step("s1", gone), ask()]);
    assert!(p[0].contains("not connected"), "{p:?}");
    let not_local = TryTarget::Local {
        account_id: f.account_a,
        model_id: "big".into(),
    };
    let p = problems(&f, vec![try_step("s1", not_local), ask()]);
    assert!(p[0].contains("not on this computer"), "{p:?}");
    let mut chain = Chain::new(
        EmployeeId::new(),
        vec![try_step("s1", provider("b", "other")), ask()],
    );
    chain.version = 2;
    let p = validate_chain(&chain, &f.director, &f.snap, &f.accounts);
    assert_eq!(p.len(), 2, "{p:?}");
}

#[test]
fn eligibility_report_gives_a_verdict_per_try_block() {
    let f = fixture();
    let chain = Chain::new(
        f.director.employee_id,
        vec![
            try_step("ok", provider("b", "other")),
            try_step("weak", provider("c", "small")),
            ask(),
        ],
    );
    let r = eligibility_report(
        &chain,
        &f.director,
        &f.snap,
        &f.accounts,
        &Requirements::default(),
    );
    assert_eq!(r.minimum_tier, Some(Tier::Strong));
    assert!(r.steps["ok"].eligible && r.steps["ok"].reason.is_none());
    assert!(!r.steps["weak"].eligible);
    assert!(r.steps["weak"].reason.as_deref().unwrap().contains("Light"));
    assert_eq!(r.steps.len(), 2);
    let spec = subject(Position::Specialist);
    let r = eligibility_report(
        &Chain::new(spec.employee_id, vec![]),
        &spec,
        &f.snap,
        &f.accounts,
        &Requirements::default(),
    );
    assert_eq!(r.minimum_tier, None);
}

#[test]
fn eligibility_report_marks_the_owners_choice_with_its_warnings() {
    let f = fixture();
    let small = model("c", "small", Price::paid(0.1, 0.1));
    let accepted = aai_staffing::UnratedOverride {
        id: "o1".into(),
        employee_id: f.director.employee_id,
        model: small.facts.key.clone(),
        reason: "owner's choice".into(),
        granted_by: "user".into(),
        session_id: "s".into(),
        granted_at: chrono::Utc::now(),
        revoked_at: None,
        revoked_by: None,
        revoke_reason: None,
        accepts: vec!["tier_too_low".into()],
    };
    let mut snap = f.snap.clone();
    snap.overrides.push(accepted);
    let chain = Chain::new(
        f.director.employee_id,
        vec![
            try_step("ok", provider("b", "other")),
            try_step("chosen", provider("c", "small")),
            ask(),
        ],
    );
    let r = eligibility_report(
        &chain,
        &f.director,
        &snap,
        &f.accounts,
        &Requirements::default(),
    );
    // Allowed by the owner's choice: still eligible, with the warnings they accepted.
    let chosen = &r.steps["chosen"];
    assert!(chosen.eligible && chosen.owner_choice && !chosen.advice);
    assert!(
        chosen.reason.as_deref().unwrap().contains("Light"),
        "{chosen:?}"
    );
    // An ordinary allowed model is no one's choice and carries no warning.
    let ok = &r.steps["ok"];
    assert!(ok.eligible && !ok.owner_choice && ok.reason.is_none());
    // Without the choice the same model is only advised against.
    let r = eligibility_report(
        &chain,
        &f.director,
        &f.snap,
        &f.accounts,
        &Requirements::default(),
    );
    assert!(
        !r.steps["chosen"].eligible && r.steps["chosen"].advice && !r.steps["chosen"].owner_choice
    );
}

#[test]
fn json_matches_the_editor_types() {
    let employee = EmployeeId::new();
    let account = AccountId::new();
    let chain = Chain::new(
        employee,
        vec![
            ChainStep::Try(TryStep {
                id: "b-1".into(),
                target: TryTarget::Account {
                    account_id: account,
                    model_id: "m".into(),
                },
                max_attempts: 2,
                on_failure: vec![FailureCondition::SignIn, FailureCondition::ProviderDown],
            }),
            ChainStep::Wait(WaitStep {
                id: "b-2".into(),
                seconds: 30,
            }),
            ChainStep::Stop { id: "b-3".into() },
        ],
    );
    let json = serde_json::to_value(&chain).unwrap();
    assert_eq!(
        json,
        serde_json::json!({
            "version": 1,
            "employee_id": employee.to_string(),
            "steps": [
                {"type": "try", "id": "b-1",
                 "target": {"kind": "account", "account_id": account.to_string(), "model_id": "m"},
                 "max_attempts": 2, "on_failure": ["sign_in", "provider_down"]},
                {"type": "wait", "id": "b-2", "seconds": 30},
                {"type": "stop", "id": "b-3"}
            ]
        })
    );
    let back: Chain = serde_json::from_value(json).unwrap();
    assert_eq!(back, chain);
    let ask: ChainStep = serde_json::from_str(r#"{"type":"ask_owner","id":"e"}"#).unwrap();
    assert!(ask.is_end());
    let provider: TryTarget =
        serde_json::from_str(r#"{"kind":"provider","provider":"open_ai","model_id":"x"}"#).unwrap();
    assert_eq!(provider.model_id(), "x");
}

#[test]
fn failure_kinds_map_to_conditions() {
    use FailureCondition as C;
    for (kind, want) in [
        ("rate_limited", &[C::RateLimited][..]),
        ("quota_exhausted", &[C::OutOfCredits]),
        ("usage_limit", &[C::UsageLimit, C::OutOfCredits]),
        ("auth", &[C::SignIn]),
        ("missing_credential", &[C::SignIn]),
        ("model_not_found", &[C::ModelUnavailable]),
        ("context_too_long", &[C::ModelUnavailable]),
        ("timeout", &[C::Network]),
        ("server", &[C::ServerError]),
        ("outage", &[C::ServerError]),
        ("provider_down", &[C::ProviderDown]),
        ("invalid_request", &[]),
        ("no_route", &[]),
    ] {
        assert_eq!(C::for_failure_kind(kind), want, "{kind}");
    }
    for c in C::ALL {
        assert_eq!(serde_json::to_value(c).unwrap(), c.as_str());
    }
    let t = TryStep {
        id: "x".into(),
        target: provider("a", "b"),
        max_attempts: 1,
        on_failure: vec![C::Any],
    };
    assert!(t.moves_on(C::Network));
    assert!(t.moves_on_kind("rate_limited"));
    assert!(
        !t.moves_on_kind("invalid_request"),
        "a bad request never moves on"
    );
    let credits = TryStep {
        on_failure: vec![C::OutOfCredits],
        ..t
    };
    assert!(credits.moves_on_kind("usage_limit"));
    assert!(!credits.moves_on_kind("network"));
}
