use super::*;
use crate::fallback::breaker::BreakerScope;
use crate::fallback::chain::ChainEntry;
use crate::fallback::cost::cost_class;
use crate::fallback::failure::FailureKind;
use crate::fallback::test_db::candidate;
use aai_gateway::{InfoSource, Pricing};
use chrono::Utc;

struct World {
    a1: AccountId,
    a2: AccountId,
    o1: AccountId,
    l1: AccountId,
    providers: HashMap<AccountId, ProviderKind>,
}

fn world() -> World {
    let (a1, a2, o1, l1) = (
        AccountId::new(),
        AccountId::new(),
        AccountId::new(),
        AccountId::new(),
    );
    let providers = HashMap::from([
        (a1, ProviderKind::Anthropic),
        (a2, ProviderKind::Anthropic),
        (o1, ProviderKind::OpenAi),
        (l1, ProviderKind::Ollama),
    ]);
    World {
        a1,
        a2,
        o1,
        l1,
        providers,
    }
}

fn local(account: AccountId, model: &str) -> Candidate {
    let mut c = candidate(account, ProviderKind::Ollama, model);
    c.local = true;
    c
}

fn priced(mut c: Candidate, per_mtok: f64) -> Candidate {
    c.pricing = Some(Pricing {
        input_per_mtok: per_mtok,
        output_per_mtok: 0.0,
        source: InfoSource::Provider,
    });
    c
}

fn open(account: AccountId, model: &str) -> Exclusion {
    Exclusion {
        account_id: account,
        model_id: model.into(),
        account_name: "x".into(),
        reason: ExclusionReason::CircuitOpen {
            scope: BreakerScope::Model,
            until: Some(Utc::now()),
            cause: FailureKind::RateLimited,
            needs_owner: false,
        },
    }
}

struct Case<'a> {
    chain: FallbackChain,
    candidates: Vec<Candidate>,
    exclusions: Vec<Exclusion>,
    exclude: Vec<ModelRef>,
    refused: HashMap<ModelRef, Vec<String>>,
    w: &'a World,
}

impl<'a> Case<'a> {
    fn new(w: &'a World, chain: FallbackChain, candidates: Vec<Candidate>) -> Self {
        Self {
            chain,
            candidates,
            exclusions: vec![],
            exclude: vec![],
            refused: HashMap::new(),
            w,
        }
    }

    fn run(&self) -> Result<Choice, PlanError> {
        let cost = |c: &Candidate| cost_class(c, None);
        choose(&PlanInput {
            chain: &self.chain,
            candidates: &self.candidates,
            exclusions: &self.exclusions,
            providers: &self.w.providers,
            exclude: &self.exclude,
            refused: &self.refused,
            cost: &cost,
        })
    }

    fn pick(&self) -> (AccountId, String, ChoiceSource) {
        let c = self.run().unwrap();
        (c.candidate.account_id, c.candidate.model_id, c.source)
    }
}

#[test]
fn the_owners_order_beats_the_router_ranking() {
    let w = world();
    let case = Case::new(
        &w,
        FallbackChain::new(vec![
            ChainEntry::model("claude").on_account(w.a1),
            ChainEntry::model("gpt").on_account(w.o1),
        ]),
        vec![
            candidate(w.o1, ProviderKind::OpenAi, "gpt"),
            candidate(w.a2, ProviderKind::Anthropic, "claude"),
            candidate(w.a1, ProviderKind::Anthropic, "claude"),
        ],
    );
    let c = case.run().unwrap();
    assert_eq!(
        (c.candidate.account_id, c.source),
        (w.a1, ChoiceSource::Chain(0))
    );
    assert!(!c.rotated_account && !c.on_fallback(&case.chain));
    assert_eq!(c.preferred_unavailable, None);
}

#[test]
fn accounts_rotate_before_the_model_changes() {
    let w = world();
    let mut case = Case::new(
        &w,
        FallbackChain::new(vec![
            ChainEntry::model("claude").on_account(w.a1),
            ChainEntry::model("gpt"),
        ]),
        vec![
            candidate(w.o1, ProviderKind::OpenAi, "gpt"),
            candidate(w.a2, ProviderKind::Anthropic, "claude"),
        ],
    );
    case.exclusions = vec![open(w.a1, "claude")];
    let c = case.run().unwrap();
    assert_eq!(
        (c.candidate.account_id, c.source),
        (w.a2, ChoiceSource::Chain(0))
    );
    assert!(c.rotated_account);
    assert!(!c.on_fallback(&case.chain), "same model: not a fallback");
}

#[test]
fn rotation_never_crosses_providers_and_the_reason_is_kept() {
    let w = world();
    let mut case = Case::new(
        &w,
        FallbackChain::new(vec![
            ChainEntry::model("claude").on_account(w.a1),
            ChainEntry::provider(ProviderKind::OpenAi),
        ]),
        // OpenAI also lists a model called "claude": not the same provider.
        vec![
            candidate(w.o1, ProviderKind::OpenAi, "claude"),
            candidate(w.o1, ProviderKind::OpenAi, "gpt"),
        ],
    );
    case.exclusions = vec![open(w.a1, "claude")];
    let c = case.run().unwrap();
    assert_eq!(c.source, ChoiceSource::Chain(1));
    assert!(c.on_fallback(&case.chain));
    let why = c.preferred_unavailable.unwrap();
    assert!(
        why.starts_with("claude (anthropic)") && why.contains("rate limit"),
        "{why}"
    );
}

#[test]
fn a_provider_step_picks_its_cheapest_equally_suitable_model() {
    let w = world();
    let case = Case::new(
        &w,
        FallbackChain::new(vec![ChainEntry::provider(ProviderKind::OpenAi)]),
        vec![
            candidate(w.o1, ProviderKind::OpenAi, "unknown-price"),
            priced(candidate(w.o1, ProviderKind::OpenAi, "dear"), 10.0),
            priced(candidate(w.o1, ProviderKind::OpenAi, "cheap"), 1.0),
        ],
    );
    assert_eq!(case.pick().1, "cheap");
}

#[test]
fn after_the_chain_any_cloud_option_then_local_last() {
    let w = world();
    let chain = FallbackChain::new(vec![ChainEntry::model("claude")]);
    let mut case = Case::new(
        &w,
        chain,
        vec![
            local(w.l1, "llama"),
            candidate(w.o1, ProviderKind::OpenAi, "gpt"),
        ],
    );
    let (_, model, source) = case.pick();
    assert_eq!((model.as_str(), source), ("gpt", ChoiceSource::AnyOption));
    // Every cloud option out: the local model is the last resort.
    case.exclude = vec![ModelRef::new(w.o1, "gpt")];
    let (_, model, source) = case.pick();
    assert_eq!(
        (model.as_str(), source),
        ("llama", ChoiceSource::LocalLastResort)
    );
    // Unless the owner turned that off.
    case.chain.local_last_resort = false;
    let Err(PlanError::Exhausted(e)) = case.run() else {
        panic!("expected exhaustion")
    };
    assert!(e.to_string().starts_with("all options exhausted: "));
}

#[test]
fn an_exclusive_chain_still_allows_the_local_last_resort() {
    let w = world();
    let chain = FallbackChain {
        entries: vec![ChainEntry::model("claude")],
        only_listed: true,
        local_last_resort: true,
    };
    let case = Case::new(
        &w,
        chain,
        vec![
            candidate(w.o1, ProviderKind::OpenAi, "gpt"),
            local(w.l1, "llama"),
        ],
    );
    assert_eq!(case.pick().2, ChoiceSource::LocalLastResort);
}

#[test]
fn exhaustion_lists_every_option_and_why() {
    let w = world();
    let chain = FallbackChain {
        entries: vec![ChainEntry::model("claude")],
        only_listed: true,
        local_last_resort: false,
    };
    let mut case = Case::new(
        &w,
        chain,
        vec![
            candidate(w.a1, ProviderKind::Anthropic, "claude"),
            candidate(w.o1, ProviderKind::OpenAi, "gpt"),
        ],
    );
    case.exclude = vec![ModelRef::new(w.a1, "claude")];
    case.exclusions = vec![open(w.a2, "claude")];
    let Err(PlanError::Exhausted(e)) = case.run() else {
        panic!("expected exhaustion")
    };
    let text = e.to_string();
    assert_eq!(e.options.len(), 3, "{text}");
    assert!(text.contains("rate limit"), "{text}");
    assert!(text.contains("already failed for this work"), "{text}");
    assert!(
        text.contains("not in the employee's fallback chain"),
        "{text}"
    );
}

#[test]
fn refused_options_are_never_used_and_refusing_all_waits_for_the_owner() {
    let w = world();
    let mut case = Case::new(
        &w,
        FallbackChain::new(vec![
            ChainEntry::model("claude"),
            ChainEntry::model("small"),
        ]),
        vec![
            candidate(w.a1, ProviderKind::Anthropic, "claude"),
            candidate(w.o1, ProviderKind::OpenAi, "small"),
        ],
    );
    case.exclude = vec![ModelRef::new(w.a1, "claude")];
    case.refused = HashMap::from([(
        ModelRef::new(w.o1, "small"),
        vec!["too weak for a director".to_string()],
    )]);
    let Err(PlanError::NoEligible(e)) = case.run() else {
        panic!("a refused model must not be used as a downgrade")
    };
    assert_eq!(e.refused.len(), 1);
    assert!(
        e.to_string()
            .starts_with("no eligible option, waiting for the owner")
    );
    assert!(e.to_string().contains("too weak for a director"));
}

#[test]
fn a_refused_option_is_skipped_when_an_eligible_one_remains() {
    let w = world();
    let mut case = Case::new(
        &w,
        FallbackChain::new(vec![ChainEntry::model("weak"), ChainEntry::model("strong")]),
        vec![
            candidate(w.o1, ProviderKind::OpenAi, "weak"),
            candidate(w.a1, ProviderKind::Anthropic, "strong"),
        ],
    );
    case.refused = HashMap::from([(ModelRef::new(w.o1, "weak"), vec!["no".into()])]);
    let c = case.run().unwrap();
    assert_eq!(c.candidate.model_id, "strong");
    assert!(c.preferred_unavailable.unwrap().contains("not eligible"));
}

#[test]
fn step_rules_travel_with_the_choice() {
    let w = world();
    let rules = crate::fallback::steps::StepRules {
        advance_on: vec![FailureKind::UsageLimit],
        max_attempts: Some(5),
        backoff_ms: Some(100),
    };
    let case = Case::new(
        &w,
        FallbackChain::new(vec![ChainEntry::model("gpt").with_rules(rules.clone())]),
        vec![candidate(w.o1, ProviderKind::OpenAi, "gpt")],
    );
    assert_eq!(case.run().unwrap().rules, rules);
}

#[test]
fn an_empty_chain_follows_the_router_and_is_never_a_fallback() {
    let w = world();
    let case = Case::new(
        &w,
        FallbackChain::default(),
        vec![
            candidate(w.o1, ProviderKind::OpenAi, "gpt"),
            candidate(w.a1, ProviderKind::Anthropic, "claude"),
        ],
    );
    let c = case.run().unwrap();
    assert_eq!(
        (c.candidate.account_id, c.source),
        (w.o1, ChoiceSource::AnyOption)
    );
    assert!(!c.on_fallback(&case.chain));
}

#[test]
fn same_model_candidates_move_ahead_after_a_failure_keeping_rank_order() {
    let w = world();
    let a3 = AccountId::new();
    let failed = candidate(w.a1, ProviderKind::Anthropic, "claude");
    let mut rest = vec![
        candidate(w.o1, ProviderKind::OpenAi, "gpt"),
        candidate(w.a2, ProviderKind::Anthropic, "haiku"),
        candidate(w.a2, ProviderKind::Anthropic, "claude"),
        candidate(w.o1, ProviderKind::OpenAi, "claude"),
        candidate(a3, ProviderKind::Anthropic, "claude"),
    ];
    prefer_same_model(&mut rest, &failed);
    let order: Vec<(AccountId, &str)> = rest
        .iter()
        .map(|c| (c.account_id, c.model_id.as_str()))
        .collect();
    assert_eq!(
        order,
        vec![
            (w.a2, "claude"),
            (a3, "claude"),
            (w.o1, "gpt"),
            (w.a2, "haiku"),
            (w.o1, "claude"),
        ]
    );
}
