use crate::common::*;
use aai_core::id::AccountId;
use aai_staffing::{
    AvailableModel, ChainStep, ModelReviewStats, PROPOSAL_END_ID, Position, Preference, Price,
    ProposalPrefs, ReviewSnapshot, Tier, TryTarget, account_index, propose_chain,
    propose_for_company, validate_chain,
};

fn model_ids(p: &aai_staffing::ChainProposal) -> Vec<String> {
    p.steps
        .iter()
        .filter_map(ChainStep::as_try)
        .map(|t| t.target.model_id().to_string())
        .collect()
}

/// Two strong models at provider A, one at B, one at C.
fn market() -> Vec<AvailableModel> {
    vec![
        model("a", "a-1", Price::paid(3.0, 15.0)),
        model("a", "a-2", Price::paid(2.0, 10.0)),
        model("b", "b-1", Price::paid(5.0, 20.0)),
        model("c", "c-1", Price::paid(1.0, 2.0)),
    ]
}

#[test]
fn proposal_spreads_providers() {
    let available = market();
    let rated: Vec<_> = available
        .iter()
        .map(|m| (&m.facts.key, Tier::Strong))
        .collect();
    let director = subject(Position::Director);
    let snap = snapshot(book(&rated), &available, &[&director], vec![]);
    let p = propose_chain(
        &director,
        &available,
        &snap,
        &ReviewSnapshot::default(),
        &ProposalPrefs::default(),
    );
    // Equal tiers: quality first falls back to price (c-1, a-2, a-1, b-1);
    // A's second model only comes after every other provider's first.
    assert_eq!(model_ids(&p), ["c-1", "a-2", "b-1", "a-1"]);
    assert_eq!(p.providers, 3);
    let first_three: Vec<_> = model_ids(&p)[..3]
        .iter()
        .map(|m| m[..1].to_string())
        .collect();
    let mut distinct = first_three.clone();
    distinct.sort();
    distinct.dedup();
    assert_eq!(distinct.len(), 3, "{first_three:?}");
    // Ends by asking the owner, with a reason for every block.
    assert!(matches!(p.steps.last(), Some(ChainStep::AskOwner { id }) if id == PROPOSAL_END_ID));
    for s in &p.steps {
        assert!(p.reasons.contains_key(s.id()), "no reason for {}", s.id());
    }
    assert!(p.reasons["step-2"].contains("different provider"));
    assert!(p.reasons["step-4"].contains("same provider as step 2"));
}

#[test]
fn proposal_keeps_only_eligible_models_and_never_a_weak_boss() {
    let available = market();
    let ceo = subject(Position::Ceo);
    let snap = snapshot(
        book(&[
            (&available[0].facts.key, Tier::Frontier),
            (&available[1].facts.key, Tier::Light),
            (&available[2].facts.key, Tier::Strong),
        ]),
        &available,
        &[&ceo],
        vec![],
    );
    let p = propose_chain(
        &ceo,
        &available,
        &snap,
        &ReviewSnapshot::default(),
        &ProposalPrefs::default(),
    );
    assert_eq!(model_ids(&p), ["a-1"]);
    assert_eq!(p.excluded.len(), 3);
    assert_eq!(p.tiers["step-1"], Tier::Frontier);
    let accounts = account_index(&available);
    assert!(validate_chain(&p.to_chain(), &ceo, &snap, &accounts).is_empty());
}

#[test]
fn nothing_eligible_means_wait_and_ask() {
    let available = market();
    let ceo = subject(Position::Ceo);
    let snap = snapshot(book(&[]), &available, &[&ceo], vec![]);
    let p = propose_chain(
        &ceo,
        &available,
        &snap,
        &ReviewSnapshot::default(),
        &ProposalPrefs::default(),
    );
    assert!(p.steps.is_empty());
    assert!(p.summary.as_deref().unwrap().contains("wait and ask you"));
    assert_eq!(p.excluded.len(), 4);
}

#[test]
fn cost_first_puts_local_then_free_then_cheapest_and_unknown_last() {
    let available = vec![
        model("paid", "pricey", Price::paid(10.0, 30.0)),
        model("unknown", "mystery", Price::Unknown),
        model("cheap", "cheap", Price::paid(0.1, 0.2)),
        model("free", "gratis", Price::FreeTier),
        model("ollama", "local", Price::Local),
    ];
    let spec = subject(Position::Specialist);
    let snap = snapshot(book(&[]), &available, &[&spec], vec![]);
    let prefs = ProposalPrefs {
        preference: Preference::CostFirst,
        max_steps: 10,
        ..ProposalPrefs::default()
    };
    let p = propose_chain(&spec, &available, &snap, &ReviewSnapshot::default(), &prefs);
    assert_eq!(
        model_ids(&p),
        ["local", "gratis", "cheap", "pricey", "mystery"]
    );
    assert!(p.reasons["step-5"].contains("not counted as free"));
}

#[test]
fn unknown_price_is_never_treated_as_free_even_with_one_slot() {
    let available = vec![
        model("unknown", "mystery", Price::Unknown),
        model("paid", "pricey", Price::paid(50.0, 50.0)),
    ];
    let spec = subject(Position::Specialist);
    let snap = snapshot(book(&[]), &available, &[&spec], vec![]);
    let prefs = ProposalPrefs {
        preference: Preference::CostFirst,
        max_steps: 1,
        ..ProposalPrefs::default()
    };
    let p = propose_chain(&spec, &available, &snap, &ReviewSnapshot::default(), &prefs);
    assert_eq!(model_ids(&p), ["pricey"]);
}

#[test]
fn local_models_go_last_for_bosses_even_cost_first() {
    let available = vec![
        model("ollama", "local-big", Price::Local),
        model("a", "cloud", Price::paid(3.0, 15.0)),
    ];
    let director = subject(Position::Director);
    let rated: Vec<_> = available
        .iter()
        .map(|m| (&m.facts.key, Tier::Strong))
        .collect();
    let snap = snapshot(book(&rated), &available, &[&director], vec![]);
    let prefs = ProposalPrefs {
        preference: Preference::CostFirst,
        ..ProposalPrefs::default()
    };
    let p = propose_chain(
        &director,
        &available,
        &snap,
        &ReviewSnapshot::default(),
        &prefs,
    );
    assert_eq!(model_ids(&p), ["cloud", "local-big"]);
    assert!(matches!(
        p.steps[1],
        ChainStep::Try(ref t) if matches!(t.target, TryTarget::Local { .. })
    ));
    assert!(p.reasons["step-2"].contains("kept last"));
    // A specialist with cost first gets the local model first.
    let spec = subject(Position::Specialist);
    let p = propose_chain(&spec, &available, &snap, &ReviewSnapshot::default(), &prefs);
    assert_eq!(model_ids(&p), ["local-big", "cloud"]);
}

#[test]
fn measured_reviews_order_models_of_one_tier() {
    let available = vec![
        model("a", "good", Price::paid(9.0, 9.0)),
        model("b", "meh", Price::paid(1.0, 1.0)),
    ];
    let rated: Vec<_> = available
        .iter()
        .map(|m| (&m.facts.key, Tier::Standard))
        .collect();
    let manager = subject(Position::Manager);
    let snap = snapshot(book(&rated), &available, &[&manager], vec![]);
    let stats = |k: &aai_staffing::ModelKey, accepted| ModelReviewStats {
        model: k.clone(),
        reviewed: 40,
        accepted,
        change_requests: 40 - accepted,
        failures: 0,
        since: None,
    };
    let reviews = ReviewSnapshot::from_stats([
        stats(&available[0].facts.key, 36),
        stats(&available[1].facts.key, 20),
    ]);
    let p = propose_chain(
        &manager,
        &available,
        &snap,
        &reviews,
        &ProposalPrefs::default(),
    );
    assert_eq!(model_ids(&p), ["good", "meh"]);
    assert!(p.reasons["step-1"].contains("36 of 40"));
}

#[test]
fn several_accounts_of_one_provider_become_any_account() {
    let available = vec![
        model_on(AccountId::new(), "a", "m", Price::paid(1.0, 1.0)),
        model_on(AccountId::new(), "a", "m", Price::paid(1.0, 1.0)),
        model_on(AccountId::new(), "b", "n", Price::paid(1.0, 1.0)),
    ];
    let spec = subject(Position::Specialist);
    let snap = snapshot(book(&[]), &available, &[&spec], vec![]);
    let p = propose_chain(
        &spec,
        &available,
        &snap,
        &ReviewSnapshot::default(),
        &ProposalPrefs::default(),
    );
    let targets: Vec<_> = p
        .steps
        .iter()
        .filter_map(ChainStep::as_try)
        .map(|t| t.target.clone())
        .collect();
    assert!(matches!(&targets[0], TryTarget::Provider { provider, .. } if provider == "a"));
    assert!(matches!(&targets[1], TryTarget::Account { .. }));
    assert!(p.reasons["step-1"].contains("any of 2 a accounts"));
}

#[test]
fn company_proposals_cover_every_employee() {
    let available = market();
    let rated: Vec<_> = available
        .iter()
        .map(|m| (&m.facts.key, Tier::Strong))
        .collect();
    let people = [
        subject(Position::Ceo),
        subject(Position::Director),
        subject(Position::Specialist),
    ];
    let refs: Vec<_> = people.iter().collect();
    let snap = snapshot(book(&rated), &available, &refs, vec![]);
    let all = propose_for_company(
        &people,
        &available,
        &snap,
        &ReviewSnapshot::default(),
        &ProposalPrefs::default(),
    );
    assert_eq!(all.len(), 3);
    assert!(all[0].steps.is_empty(), "no Frontier model: the CEO waits");
    assert_eq!(all[1].employee_id, people[1].employee_id);
    assert!(!all[1].steps.is_empty());
}

#[test]
fn practice_mode_is_proposed_only_when_nothing_real_is_connected() {
    let practice = model("mock", "mock-fast", Price::Local);
    let real = model("ollama", "llama", Price::Local);
    let worker = subject(Position::Specialist);
    let propose = |available: &[AvailableModel]| {
        let snap = snapshot(book(&[]), available, &[&worker], vec![]);
        propose_chain(
            &worker,
            available,
            &snap,
            &ReviewSnapshot::default(),
            &ProposalPrefs::default(),
        )
    };
    let p = propose(&[practice.clone(), real]);
    assert_eq!(model_ids(&p), ["llama"]);
    assert_eq!(p.excluded.len(), 1);
    assert_eq!(p.excluded[0].model.provider, "mock");
    assert_eq!(model_ids(&propose(&[practice])), ["mock-fast"]);
}
