use super::*;
use aai_core::id::AccountId;
use aai_gateway::ProviderKind;
use std::collections::HashMap;

struct W {
    a1: AccountId,
    a2: AccountId,
    providers: HashMap<AccountId, ProviderKind>,
}

fn world() -> W {
    let (a1, a2) = (AccountId::new(), AccountId::new());
    W {
        a1,
        a2,
        providers: HashMap::from([(a1, ProviderKind::Anthropic), (a2, ProviderKind::Anthropic)]),
    }
}

#[test]
fn targets_resolve_and_match() {
    let w = world();
    let gone = ChainTarget {
        account_id: Some(AccountId::new()),
        ..ChainEntry::model("claude").target
    }
    .resolved(&w.providers);
    assert_eq!(gone.provider, None);
    assert!(!gone.matches(w.a1, ProviderKind::Anthropic, "claude"));
    let t = ChainEntry::model("claude")
        .on_account(w.a1)
        .target
        .resolved(&w.providers);
    assert!(t.matches(w.a2, ProviderKind::Anthropic, "claude"));
    assert!(!t.matches(w.a2, ProviderKind::Anthropic, "other"));
    assert_eq!(t.label(), "claude (anthropic)");
    assert_eq!(
        ChainEntry::provider(ProviderKind::OpenAi).target.label(),
        "any open_ai model"
    );
}

#[test]
fn chains_deserialize_with_defaults() {
    let chain: FallbackChain = serde_json::from_value(serde_json::json!({
        "entries": [{"model_id": "claude", "provider": "anthropic",
                     "rules": {"advance_on": ["usage_limit"], "max_attempts": 2}}]
    }))
    .unwrap();
    assert!(chain.local_last_resort && !chain.only_listed);
    assert_eq!(
        chain.entries[0].target.provider,
        Some(ProviderKind::Anthropic)
    );
    assert_eq!(chain.entries[0].rules.max_attempts, Some(2));
}
