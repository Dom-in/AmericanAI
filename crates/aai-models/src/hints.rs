//! [`CatalogHints`]: price, tier, capability and owner-setting lookup by
//! provider + account + model, for the router.
//!
//! The router's selection is pure and synchronous over a snapshot, so the
//! trait is synchronous too: load a [`HintsSnapshot`] with
//! [`CatalogStore::hints_snapshot`] when building the router's snapshot, then
//! look values up without I/O.
//!
//! An account's own entry wins. Where it is silent (no price, unknown tier,
//! unknown capability) the provider-wide entry (scope `*`) fills the gap. A
//! provider-wide entry that is disabled disables the model on every account.

use crate::error::{CatalogError, Result};
use crate::store::{CatalogStore, ENTRY_COLS, entry_from_row};
use crate::types::{
    AccessTier, Capability, CapabilitySet, CapabilityValue, CatalogEntry, OwnerSettings,
    PROVIDER_WIDE, PriceInfo, TierInfo,
};
use aai_core::id::AccountId;
use aai_gateway::{ProviderKind, Support};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// What the catalogue knows about one model on one account.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelHints {
    pub provider: ProviderKind,
    pub account_id: Option<AccountId>,
    pub model_id: String,
    pub family: String,
    pub display_name: String,
    pub context_window: Option<u32>,
    pub max_output_tokens: Option<u32>,
    pub local: bool,
    pub capabilities: CapabilitySet,
    pub pricing: Option<PriceInfo>,
    pub access: TierInfo,
    pub settings: OwnerSettings,
    pub available: bool,
}

pub trait CatalogHints: Send + Sync {
    /// Merged hints, or `None` when the catalogue has no entry for the model.
    fn hints(
        &self,
        provider: ProviderKind,
        account: Option<AccountId>,
        model_id: &str,
    ) -> Option<ModelHints>;

    /// The known price, or `None` (unknown is never zero).
    fn pricing(
        &self,
        provider: ProviderKind,
        account: Option<AccountId>,
        model_id: &str,
    ) -> Option<PriceInfo> {
        self.hints(provider, account, model_id)
            .and_then(|h| h.pricing)
    }

    /// The access tier; [`AccessTier::Unknown`] when nothing is recorded.
    fn access_tier(
        &self,
        provider: ProviderKind,
        account: Option<AccountId>,
        model_id: &str,
    ) -> TierInfo {
        self.hints(provider, account, model_id)
            .map(|h| h.access)
            .unwrap_or_default()
    }

    fn capability(
        &self,
        provider: ProviderKind,
        account: Option<AccountId>,
        model_id: &str,
        capability: Capability,
    ) -> CapabilityValue {
        self.hints(provider, account, model_id)
            .map(|h| h.capabilities.get(capability))
            .unwrap_or_else(CapabilityValue::unknown)
    }

    /// The owner's settings; defaults (enabled, no limits) for unknown models.
    fn settings(
        &self,
        provider: ProviderKind,
        account: Option<AccountId>,
        model_id: &str,
    ) -> OwnerSettings {
        self.hints(provider, account, model_id)
            .map(|h| h.settings)
            .unwrap_or_default()
    }
}

/// Rows kept in one snapshot; a larger catalogue is an error, not a silent cut.
pub const MAX_SNAPSHOT_ROWS: i64 = 200_000;

/// The whole catalogue in memory, keyed by (provider, scope key, model id).
#[derive(Debug, Clone, Default)]
pub struct HintsSnapshot {
    entries: HashMap<(ProviderKind, String, String), CatalogEntry>,
}

impl HintsSnapshot {
    pub fn from_entries(entries: impl IntoIterator<Item = CatalogEntry>) -> Self {
        Self {
            entries: entries
                .into_iter()
                .map(|e| {
                    let scope = e
                        .account_id
                        .map_or_else(|| PROVIDER_WIDE.to_string(), |a| a.to_string());
                    ((e.provider, scope, e.model_id.clone()), e)
                })
                .collect(),
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn entry(
        &self,
        provider: ProviderKind,
        scope: String,
        model_id: &str,
    ) -> Option<&CatalogEntry> {
        self.entries.get(&(provider, scope, model_id.to_string()))
    }
}

fn merge(own: &CatalogEntry, wide: Option<&CatalogEntry>) -> ModelHints {
    let mut capabilities = own.capabilities.clone();
    let mut access = own.access.clone();
    let mut pricing = own.pricing.clone();
    let mut settings = own.settings.clone();
    if let Some(w) = wide {
        for c in Capability::ALL {
            if capabilities.support(c) == Support::Unknown
                && w.capabilities.support(c) != Support::Unknown
            {
                capabilities.set(c, w.capabilities.get(c));
            }
        }
        if access.tier == AccessTier::Unknown {
            access = w.access.clone();
        }
        if pricing.is_none() {
            pricing = w.pricing.clone();
        }
        settings.enabled &= w.settings.enabled;
    }
    ModelHints {
        provider: own.provider,
        account_id: own.account_id,
        model_id: own.model_id.clone(),
        family: own.family.clone(),
        display_name: own.display_name.clone(),
        context_window: own.context_window.or(wide.and_then(|w| w.context_window)),
        max_output_tokens: own
            .max_output_tokens
            .or(wide.and_then(|w| w.max_output_tokens)),
        local: own.local,
        capabilities,
        pricing,
        access,
        settings,
        available: own.available,
    }
}

impl CatalogHints for HintsSnapshot {
    fn hints(
        &self,
        provider: ProviderKind,
        account: Option<AccountId>,
        model_id: &str,
    ) -> Option<ModelHints> {
        let wide = self.entry(provider, PROVIDER_WIDE.to_string(), model_id);
        let own = account.and_then(|a| self.entry(provider, a.to_string(), model_id));
        match (own, wide) {
            (Some(own), wide) => Some(merge(own, wide)),
            (None, Some(wide)) => Some(merge(wide, None)),
            (None, None) => None,
        }
    }
}

impl CatalogStore {
    /// Load every entry for [`CatalogHints`] lookups.
    pub async fn hints_snapshot(&self) -> Result<HintsSnapshot> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {ENTRY_COLS} FROM model_catalog m ORDER BY m.id LIMIT ?"
        )))
        .bind(MAX_SNAPSHOT_ROWS + 1)
        .fetch_all(&self.pool)
        .await?;
        if rows.len() as i64 > MAX_SNAPSHOT_ROWS {
            return Err(CatalogError::Invalid(format!(
                "the catalogue has more than {MAX_SNAPSHOT_ROWS} entries"
            )));
        }
        let entries = rows
            .iter()
            .map(entry_from_row)
            .collect::<Result<Vec<_>>>()?;
        Ok(HintsSnapshot::from_entries(entries))
    }
}
