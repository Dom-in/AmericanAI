use super::*;

fn at(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}

fn breaker(scope: BreakerScope, tripped: bool, until: Option<&str>, needs_owner: bool) -> Breaker {
    Breaker {
        scope,
        account_id: Some(AccountId::new()),
        model_id: Some("m".into()),
        provider: ProviderKind::Anthropic,
        tripped,
        failures: 1,
        until: until.map(at),
        trials: 0,
        needs_owner,
        reason: FailureKind::RateLimited,
        message: String::new(),
        retry_after_ms: None,
        updated_at: at("2026-12-18T12:00:00Z"),
    }
}

#[test]
fn phases_closed_open_half_open() {
    let cfg = BreakerConfig::default();
    let now = at("2026-12-18T12:00:00Z");
    let closed = breaker(BreakerScope::Model, false, None, false);
    assert_eq!(closed.phase(now), BreakerPhase::Closed);
    assert!(closed.admits(now, &cfg));

    let open = breaker(
        BreakerScope::Model,
        true,
        Some("2026-12-18T12:01:00Z"),
        false,
    );
    assert_eq!(open.phase(now), BreakerPhase::Open);
    assert!(!open.admits(now, &cfg));

    let mut half = breaker(
        BreakerScope::Model,
        true,
        Some("2026-12-18T12:00:00Z"),
        false,
    );
    assert_eq!(half.phase(now), BreakerPhase::HalfOpen);
    assert!(half.admits(now, &cfg));
    half.trials = cfg.half_open_trials;
    assert!(!half.admits(now, &cfg), "trials are bounded");

    let owner = breaker(BreakerScope::Account, true, None, true);
    assert_eq!(
        owner.phase(at("2099-01-01T00:00:00Z")),
        BreakerPhase::Open,
        "rejected credentials never reopen by themselves"
    );
}

#[test]
fn coverage_by_scope() {
    let b = breaker(BreakerScope::Model, true, None, false);
    let a = b.account_id.unwrap();
    assert!(b.covers(a, ProviderKind::Anthropic, "m"));
    assert!(!b.covers(a, ProviderKind::Anthropic, "other"));
    let acc = Breaker {
        scope: BreakerScope::Account,
        ..b.clone()
    };
    assert!(acc.covers(a, ProviderKind::Anthropic, "other"));
    assert!(!acc.covers(AccountId::new(), ProviderKind::Anthropic, "m"));
    let prov = Breaker {
        scope: BreakerScope::Provider,
        account_id: None,
        ..b
    };
    assert!(prov.covers(AccountId::new(), ProviderKind::Anthropic, "x"));
    assert!(!prov.covers(a, ProviderKind::OpenAi, "m"));
}

#[test]
fn each_kind_has_its_own_treatment() {
    let cfg = BreakerConfig::default();
    let scopes = |k| -> Vec<(BreakerScope, u32)> {
        effects(k, &cfg)
            .iter()
            .map(|e| (e.scope, e.threshold))
            .collect()
    };
    use BreakerScope::*;
    assert_eq!(
        scopes(FailureKind::RateLimited),
        vec![(Model, 1), (Account, 3)]
    );
    assert_eq!(scopes(FailureKind::UsageLimit), vec![(Account, 1)]);
    assert_eq!(effects(FailureKind::Auth, &cfg)[0].wait, Wait::Owner);
    assert_eq!(
        scopes(FailureKind::Outage),
        vec![(Model, 1), (Account, 3), (Provider, 5)]
    );
    assert_eq!(
        scopes(FailureKind::Network),
        vec![(Model, 1), (Account, 3), (Provider, 5)]
    );
    assert_eq!(scopes(FailureKind::ModelUnavailable), vec![(Model, 1)]);
    assert!(effects(FailureKind::ContextTooLong, &cfg).is_empty());
    assert!(effects(FailureKind::InvalidRequest, &cfg).is_empty());
}

#[test]
fn waits_respect_retry_after_back_off_and_jitter() {
    let cfg = BreakerConfig::default();
    let plain = Wait::Backoff {
        base: cfg.base,
        max: cfg.max,
        jitter: false,
    };
    let secs: Vec<u64> = (1..=8)
        .map(|n| open_for(plain, n, None, 0.0, &cfg).unwrap().as_secs())
        .collect();
    assert_eq!(secs, vec![15, 30, 60, 120, 240, 480, 900, 900]);

    // retry_after wins, even beyond the cap; only an absurd value is bounded.
    let asked = Some(Duration::from_secs(7200));
    assert_eq!(open_for(plain, 1, asked, 0.0, &cfg), asked);
    assert_eq!(
        open_for(plain, 1, Some(Duration::MAX), 0.0, &cfg),
        Some(cfg.max_provider_wait)
    );
    assert_eq!(
        open_for(Wait::Long, 1, None, 0.0, &cfg),
        Some(cfg.usage_limit_wait)
    );
    assert_eq!(open_for(Wait::Owner, 1, asked, 0.0, &cfg), None);

    let jittered = Wait::Backoff {
        base: cfg.network_base,
        max: cfg.network_max,
        jitter: true,
    };
    assert_eq!(
        open_for(jittered, 1, None, 0.0, &cfg),
        Some(Duration::from_secs(2))
    );
    assert_eq!(
        open_for(jittered, 1, None, 1.0, &cfg),
        Some(Duration::from_millis(2400))
    );
}

#[test]
fn names_and_keys() {
    assert_eq!(provider_name(ProviderKind::OpenAi), "open_ai");
    assert_eq!(parse_provider("open_ai"), Some(ProviderKind::OpenAi));
    assert_eq!(parse_provider("nope"), None);
    let a = AccountId::new();
    assert_eq!(
        Breaker::key(BreakerScope::Model, a, ProviderKind::Mock, "m"),
        format!("{a}/m")
    );
    assert_eq!(
        Breaker::key(BreakerScope::Provider, a, ProviderKind::Mock, "m"),
        "mock"
    );
    for s in [
        BreakerScope::Model,
        BreakerScope::Account,
        BreakerScope::Provider,
    ] {
        assert_eq!(BreakerScope::parse(s.as_str()), Some(s));
    }
    assert_eq!(
        add(at("2026-12-18T12:00:00Z"), Duration::MAX),
        DateTime::<Utc>::MAX_UTC
    );
}

#[test]
fn a_trial_that_never_reported_back_lapses() {
    let cfg = BreakerConfig::default();
    let mut half = breaker(
        BreakerScope::Account,
        true,
        Some("2026-12-18T12:00:00Z"),
        false,
    );
    half.trials = cfg.half_open_trials;
    assert!(!half.admits(at("2026-12-18T12:14:59Z"), &cfg));
    assert!(half.admits(at("2026-12-18T12:15:00Z"), &cfg));
}

#[test]
fn a_success_on_the_account_says_nothing_about_a_model_and_only_hints_at_credit() {
    let mut b = breaker(BreakerScope::Account, true, None, true);
    b.reason = FailureKind::Auth;
    assert_eq!(b.after_account_success(), AfterSuccess::Close);
    b.reason = FailureKind::UsageLimit;
    assert_eq!(b.after_account_success(), AfterSuccess::OneTrial);
    b.scope = BreakerScope::Model;
    assert_eq!(b.after_account_success(), AfterSuccess::Keep);
}
