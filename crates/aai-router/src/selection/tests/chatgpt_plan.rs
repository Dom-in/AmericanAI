//! An OpenAI API key and a ChatGPT plan never replace each other silently.

use super::*;

/// A ChatGPT plan first by priority, an API key, and another provider.
fn world() -> (Snapshot, [AccountId; 3]) {
    let mut plan = account(ProviderKind::ChatGptPlan, "plan");
    plan.priority = 1;
    let key = account(ProviderKind::OpenAi, "key");
    let other = account(ProviderKind::Anthropic, "other");
    let ids = [plan.id, key.id, other.id];
    let models = vec![model(&plan, "gpt"), model(&key, "gpt"), model(&other, "c")];
    (snapshot(vec![plan, key, other], models), ids)
}

fn served_by(prefs: ModelPreferences, s: &Snapshot) -> Vec<AccountId> {
    let mut req = text_request();
    req.preferences = prefs;
    let chosen = select_candidates(&req, false, s, &SelectionConfig::default());
    chosen.candidates.iter().map(|c| c.account_id).collect()
}

fn pin(id: AccountId) -> ModelPreferences {
    ModelPreferences {
        pinned_account: Some(id),
        ..Default::default()
    }
}

#[test]
fn a_plan_at_its_limit_does_not_hand_over_to_the_api_key() {
    let (mut s, [plan, key, other]) = world();
    s.accounts[0].health.unavailable_until = Some(s.now + Duration::hours(1));
    for prefs in [ModelPreferences::default(), pin(plan)] {
        assert_eq!(served_by(prefs, &s), [other]);
    }
    // The owner can still choose the key.
    assert!(served_by(pin(key), &s).contains(&key));
}

#[test]
fn a_signed_out_plan_the_owner_chose_does_not_hand_over_either() {
    let (mut s, [plan, _, other]) = world();
    s.accounts[0].enabled = false;
    assert_eq!(served_by(pin(plan), &s), [other]);
}

#[test]
fn a_failing_api_key_does_not_use_up_the_plan() {
    let (mut s, [_, key, other]) = world();
    s.accounts[1].health.unavailable_until = Some(s.now + Duration::hours(1));
    assert_eq!(served_by(pin(key), &s), [other]);
    s.accounts[1].priority = 0;
    assert_eq!(served_by(ModelPreferences::default(), &s), [other]);
}

#[test]
fn both_serve_when_the_owner_lists_both_and_the_reason_is_plain() {
    let (s, [plan, key, _]) = world();
    let both = ModelPreferences {
        named_accounts: vec![plan, key],
        ..Default::default()
    };
    let ids = served_by(both, &s);
    assert!(ids.contains(&plan) && ids.contains(&key));

    let sel = select_candidates(&text_request(), false, &s, &SelectionConfig::default());
    let e = sel.exclusions.iter().find(|e| e.account_id == key).unwrap();
    assert_eq!(e.reason, ExclusionReason::NeedsOwnerChoice);
    assert!(e.reason.to_string().contains("never replace each other"));
}

#[test]
fn api_keys_still_rotate_when_there_is_no_plan() {
    let (mut s, [plan, key, _]) = world();
    s.accounts.retain(|a| a.id != plan);
    let second = account(ProviderKind::OpenAi, "second key");
    s.models.push(model(&second, "gpt"));
    let id = second.id;
    s.accounts.push(second);
    let ids = served_by(pin(key), &s);
    assert!(ids.contains(&key) && ids.contains(&id));
}
