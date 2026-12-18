//! Catalogue value types: capabilities with provenance, prices, access tiers,
//! owner settings and the catalogue entry itself.

use aai_core::id::{AccountId, CompanyId};
use aai_gateway::{ProviderKind, Support};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Where a catalogue entry applies: one provider account, or every account of
/// a provider kind (for manual entries and provider-wide prices or tiers).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Scope {
    Account {
        id: AccountId,
        provider: ProviderKind,
    },
    Provider {
        provider: ProviderKind,
    },
}

/// `scope_key` of provider-wide rows.
pub const PROVIDER_WIDE: &str = "*";

impl Scope {
    pub fn account(id: AccountId, provider: ProviderKind) -> Self {
        Self::Account { id, provider }
    }
    pub fn provider_wide(provider: ProviderKind) -> Self {
        Self::Provider { provider }
    }
    pub fn provider(self) -> ProviderKind {
        match self {
            Self::Account { provider, .. } | Self::Provider { provider } => provider,
        }
    }
    pub fn account_id(self) -> Option<AccountId> {
        match self {
            Self::Account { id, .. } => Some(id),
            Self::Provider { .. } => None,
        }
    }
    pub(crate) fn key(self) -> String {
        match self {
            Self::Account { id, .. } => id.to_string(),
            Self::Provider { .. } => PROVIDER_WIDE.to_string(),
        }
    }
    /// The provider runs on the owner's hardware.
    pub fn is_local(self) -> bool {
        self.provider().descriptor().local
    }
}

/// One model in one scope.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ModelKey {
    pub scope: Scope,
    pub model_id: String,
}

impl ModelKey {
    pub fn new(scope: Scope, model_id: impl Into<String>) -> Self {
        Self {
            scope,
            model_id: model_id.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    Streaming,
    Tools,
    /// Image input.
    Vision,
    StructuredOutput,
    Reasoning,
    Embeddings,
    Rerank,
    Audio,
}

impl Capability {
    pub const ALL: [Capability; 8] = [
        Self::Streaming,
        Self::Tools,
        Self::Vision,
        Self::StructuredOutput,
        Self::Reasoning,
        Self::Embeddings,
        Self::Rerank,
        Self::Audio,
    ];
}

/// Where a value came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// Reported by the provider's API (the model listing).
    ProviderApi,
    /// Entered by the owner.
    Manual,
    /// Guessed from the model id. Always shown as inferred; never a price or quota.
    InferredFromName,
    /// The provider runs on the owner's hardware.
    Local,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityValue {
    pub support: Support,
    pub source: Source,
}

impl CapabilityValue {
    pub fn new(support: Support, source: Source) -> Self {
        Self { support, source }
    }
    pub fn unknown() -> Self {
        Self::new(Support::Unknown, Source::ProviderApi)
    }
    pub fn is_inferred(self) -> bool {
        self.source == Source::InferredFromName
    }
}

/// Every capability of one model. A capability without a row is unknown.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CapabilitySet(pub BTreeMap<Capability, CapabilityValue>);

impl CapabilitySet {
    pub fn get(&self, c: Capability) -> CapabilityValue {
        self.0
            .get(&c)
            .copied()
            .unwrap_or_else(CapabilityValue::unknown)
    }
    pub fn support(&self, c: Capability) -> Support {
        self.get(c).support
    }
    pub fn set(&mut self, c: Capability, v: CapabilityValue) {
        self.0.insert(c, v);
    }
}

/// Price per million tokens. Never invented: it comes from the provider's
/// listing, the owner, or (zero) from a local provider.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PriceInfo {
    pub input_per_mtok: f64,
    pub output_per_mtok: f64,
    pub cached_input_per_mtok: Option<f64>,
    /// ISO 4217 code, e.g. "USD".
    pub currency: String,
    pub source: Source,
    pub source_url: Option<String>,
    pub as_of: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessTier {
    /// Runs on the owner's hardware.
    Local,
    /// The provider itself states the model is free without limit. Requires a source URL.
    FreeUnlimitedClaimed,
    FreeDailyLimit,
    FreeMonthlyLimit,
    FreeTrial,
    PromoCredits,
    Paid,
    /// The default. Never treated as free.
    #[default]
    Unknown,
}

impl AccessTier {
    /// Tiers that claim some free use: these need the provider's statement.
    pub fn is_free_claim(self) -> bool {
        matches!(
            self,
            Self::FreeUnlimitedClaimed
                | Self::FreeDailyLimit
                | Self::FreeMonthlyLimit
                | Self::FreeTrial
                | Self::PromoCredits
        )
    }
    /// Tiers whose limit must be written down.
    pub fn needs_limit_text(self) -> bool {
        matches!(self, Self::FreeDailyLimit | Self::FreeMonthlyLimit)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TierInfo {
    pub tier: AccessTier,
    /// The limit in the provider's words, e.g. "50 requests per day".
    pub limit_text: Option<String>,
    /// `None` while the tier is unknown.
    pub source: Option<Source>,
    pub source_url: Option<String>,
    pub as_of: Option<DateTime<Utc>>,
}

/// The owner's settings for one model. Stored here; enforced by the router.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OwnerSettings {
    pub enabled: bool,
    pub favourite: bool,
    pub max_tokens_per_request: Option<u32>,
    /// `None`: every company may use the model.
    pub allowed_companies: Option<Vec<CompanyId>>,
    /// Lower is preferred, within the account.
    pub priority: i64,
}

pub const DEFAULT_PRIORITY: i64 = 100;

impl Default for OwnerSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            favourite: false,
            max_tokens_per_request: None,
            allowed_companies: None,
            priority: DEFAULT_PRIORITY,
        }
    }
}

impl OwnerSettings {
    pub fn allows_company(&self, company: CompanyId) -> bool {
        self.allowed_companies
            .as_ref()
            .is_none_or(|list| list.contains(&company))
    }
}

/// How the row entered the catalogue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    /// From a provider's model listing.
    Discovered,
    /// Registered by the owner (providers without a list endpoint).
    Manual,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogEntry {
    pub id: i64,
    pub provider: ProviderKind,
    pub account_id: Option<AccountId>,
    pub model_id: String,
    pub family: String,
    pub display_name: String,
    pub context_window: Option<u32>,
    pub max_output_tokens: Option<u32>,
    pub local: bool,
    pub origin: Origin,
    /// Name, context window and max output were set by the owner.
    pub details_manual: bool,
    pub capabilities: CapabilitySet,
    pub pricing: Option<PriceInfo>,
    pub access: TierInfo,
    pub settings: OwnerSettings,
    /// In the latest successful listing (manual entries are always available).
    pub available: bool,
    pub unavailable_since: Option<DateTime<Utc>>,
    pub first_seen_at: DateTime<Utc>,
    pub last_seen_at: Option<DateTime<Utc>>,
    pub updated_at: DateTime<Utc>,
}

impl CatalogEntry {
    pub fn scope(&self) -> Scope {
        match self.account_id {
            Some(id) => Scope::account(id, self.provider),
            None => Scope::provider_wide(self.provider),
        }
    }
    pub fn key(&self) -> ModelKey {
        ModelKey::new(self.scope(), self.model_id.clone())
    }
}

/// Serde helper for patch fields with three states, as the desktop sends
/// them: field absent = leave alone (`None`), JSON `null` = clear
/// (`Some(None)`), value = set (`Some(Some(v))`). Use with
/// `#[serde(default, deserialize_with = "crate::types::tristate", skip_serializing_if = "Option::is_none")]`.
pub fn tristate<'de, D, T>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}
