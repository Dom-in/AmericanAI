//! The owner's "Agents" pool: every connection the owner added, of three
//! kinds (API-key accounts, subscription sign-ins through a vendor CLI, local
//! models), each model with its provider, tier and status.
//!
//! Bosses pick from this pool and nothing else. Only `ready` entries are
//! offered ([`ModelCatalogue`]); the `tier` shown on an entry is filled from
//! the owner's tiers ([`ConnectedPool::with_tiers`]) and is display only:
//! eligibility always reads the owner's [`TierBook`], never a tier the pool
//! carries, so a pool entry cannot promote itself.

use crate::facts::{AvailableModel, ModelCatalogue, ModelFacts};
use crate::tier::{Tier, TierBook};
use aai_core::id::AccountId;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionKind {
    /// An API account with the owner's key (gateway `provider_accounts`).
    ApiKey,
    /// A subscription the owner signed in to through the vendor's CLI.
    Subscription,
    /// A model served on this computer.
    Local,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionStatus {
    /// Signed in, enabled and the model is listed: may be used.
    Ready,
    /// The sign-in or key is missing, expired or rejected.
    NeedsSignIn,
    /// A usage limit or the credit is used up for now.
    LimitReached,
    /// The model is missing from the latest listing, or the service is down.
    Unavailable,
    /// The owner switched it off.
    Disabled,
}

/// One model on one connection.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PoolEntry {
    /// The connection's id: the gateway account id, or the id the CLI
    /// connection was registered under (same id space, so chains can name it).
    pub connection_id: AccountId,
    pub kind: ConnectionKind,
    pub connection_name: String,
    pub provider_name: String,
    pub facts: ModelFacts,
    pub status: ConnectionStatus,
    /// Display only; see the module documentation.
    #[serde(default = "unrated")]
    pub tier: Tier,
}

fn unrated() -> Tier {
    Tier::Unrated
}

/// Everything the owner connected.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ConnectedPool {
    pub entries: Vec<PoolEntry>,
}

impl ConnectedPool {
    pub fn new(entries: Vec<PoolEntry>) -> Self {
        Self { entries }
    }

    /// Fill each entry's display tier from the owner's tiers.
    pub fn with_tiers(mut self, tiers: &TierBook) -> Self {
        for e in &mut self.entries {
            e.tier = tiers.tier_of(&e.facts.key);
        }
        self
    }

    pub fn ready(&self) -> impl Iterator<Item = &PoolEntry> {
        self.entries
            .iter()
            .filter(|e| e.status == ConnectionStatus::Ready)
    }
}

impl ModelCatalogue for ConnectedPool {
    /// Ready entries only. A local connection is always marked local.
    fn available_models(&self) -> Vec<AvailableModel> {
        self.ready()
            .map(|e| {
                let mut facts = e.facts.clone();
                facts.local |= e.kind == ConnectionKind::Local;
                AvailableModel {
                    account_id: e.connection_id,
                    account_name: e.connection_name.clone(),
                    provider_name: e.provider_name.clone(),
                    facts,
                }
            })
            .collect()
    }
}
