//! Fallback chains: the owner's ordered options for an employee (or the
//! global default), each step with its own failure rules.

use super::steps::StepRules;
use aai_core::id::AccountId;
use aai_gateway::{ProviderAccount, ProviderKind};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Which option a chain step names: a model, a provider, an account, or a
/// combination. Other accounts of the same provider may stand in for a named
/// account when they offer the same model.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChainTarget {
    /// `None`: any model of the provider or account.
    pub model_id: Option<String>,
    /// `None` with an account: the account's provider. Both `None`: any provider.
    pub provider: Option<ProviderKind>,
    pub account_id: Option<AccountId>,
}

impl ChainTarget {
    /// Fill in the provider from the named account, when it is known.
    pub fn resolved(&self, providers: &HashMap<AccountId, ProviderKind>) -> ChainTarget {
        let provider = self
            .provider
            .or_else(|| self.account_id.and_then(|a| providers.get(&a).copied()));
        ChainTarget {
            provider,
            ..self.clone()
        }
    }

    /// Whether `model_id` on `account` (of `provider`) serves this target.
    /// Call on a [`ChainTarget::resolved`] target.
    pub fn matches(&self, account: AccountId, provider: ProviderKind, model_id: &str) -> bool {
        if self.model_id.as_deref().is_some_and(|m| m != model_id) {
            return false;
        }
        match (self.provider, self.account_id) {
            (Some(p), _) => p == provider,
            // The named account is gone and its provider unknown: only it matches.
            (None, Some(a)) => a == account,
            (None, None) => true,
        }
    }

    /// Short text for events and the UI, e.g. `claude-x (anthropic)`.
    pub fn label(&self) -> String {
        let provider = self.provider.map(super::breaker::provider_name);
        match (&self.model_id, provider) {
            (Some(m), Some(p)) => format!("{m} ({p})"),
            (Some(m), None) => m.clone(),
            (None, Some(p)) => format!("any {p} model"),
            (None, None) => "any model".into(),
        }
    }
}

/// One step of a chain: the option plus its failure rules.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChainEntry {
    #[serde(flatten)]
    pub target: ChainTarget,
    #[serde(default)]
    pub rules: StepRules,
}

impl ChainEntry {
    pub fn model(model_id: impl Into<String>) -> Self {
        Self {
            target: ChainTarget {
                model_id: Some(model_id.into()),
                ..Default::default()
            },
            rules: StepRules::default(),
        }
    }

    /// Any model of a provider.
    pub fn provider(provider: ProviderKind) -> Self {
        Self::default().on_provider(provider)
    }

    pub fn on_account(mut self, account: AccountId) -> Self {
        self.target.account_id = Some(account);
        self
    }

    pub fn on_provider(mut self, provider: ProviderKind) -> Self {
        self.target.provider = Some(provider);
        self
    }

    pub fn with_rules(mut self, rules: StepRules) -> Self {
        self.rules = rules;
        self
    }
}

/// An ordered list of options for one employee (or the owner's global
/// default): the first is preferred, the rest are backups in order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FallbackChain {
    #[serde(default)]
    pub entries: Vec<ChainEntry>,
    /// Use only the chain's options (and a local model if `local_last_resort`).
    #[serde(default)]
    pub only_listed: bool,
    /// When every cloud option is out, use an available local model.
    #[serde(default = "yes")]
    pub local_last_resort: bool,
}

fn yes() -> bool {
    true
}

impl Default for FallbackChain {
    fn default() -> Self {
        Self::new(vec![])
    }
}

impl FallbackChain {
    pub fn new(entries: Vec<ChainEntry>) -> Self {
        Self {
            entries,
            only_listed: false,
            local_last_resort: true,
        }
    }

    pub fn preferred(&self) -> Option<&ChainEntry> {
        self.entries.first()
    }

    /// Whether a step names this account or its provider. A step that only
    /// names a model names no account.
    pub fn names(&self, account: &ProviderAccount) -> bool {
        self.entries.iter().any(|e| {
            e.target
                .account_id
                .map_or(e.target.provider == Some(account.provider), |id| {
                    id == account.id
                })
        })
    }
}

#[cfg(test)]
#[path = "chain_tests.rs"]
mod tests;
