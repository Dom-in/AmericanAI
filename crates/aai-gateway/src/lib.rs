//! AmericanAI Universal Model Gateway.
//!
//! Every model request in the system passes through [`Gateway`]. It owns
//! provider accounts and their credentials, the live model registry, health
//! tracking and usage recording. Agents never talk to a provider directly and
//! never see a credential.
//!
//! Layering: `types` (neutral request/response) ← `providers` (wire adapters)
//! ← `gateway` (accounts, registry, usage). Choosing *which* account and model
//! to use, and falling back between them, is the job of the `aai-router` crate.

pub mod accounts;
pub mod cache;
pub mod catalog;
pub mod chatgpt;
pub mod effort;
pub mod error;
pub mod gateway;
mod http;
pub mod profiles;
pub mod provider;
pub mod providers;
pub mod registry;
pub mod secrets;
mod sse;
pub mod types;
pub mod usage;

pub use accounts::{AccountHealth, AuthMethod, HealthStatus, ProviderAccount};
pub use cache::{BreakpointAt, CacheCapability, anthropic_min_cache_tokens, cache_capability};
pub use catalog::{
    ChatFeatures, Discovery, Endpoint, KeyTest, Protocol, ProviderDescriptor, ProviderKind, Region,
};
pub use effort::{Effort, EffortSupport, EffortUse};
pub use error::{FailureClass, ProviderError};
pub use gateway::{
    AccountPatch, BACKGROUND_USE_NOT_ALLOWED, ConnectionTestOptions, ConnectionTestPlan,
    ConnectionTestReport, DiscoveryReport, Gateway, GatewayError, KEY_NEEDED_FOR_NEW_SERVER,
    NewAccount, PAID_TEST_NEEDS_CONSENT, PLAN_IS_THE_OWNERS, PairedDevices, ProbeRefusal,
    TestBilling, probe_allowed,
};
pub use provider::{EventStream, ModelProvider, ProviderResult};
pub use providers::{MockProvider, MockStep, TRIAL_REPLY};
pub use registry::RegisteredModel;
pub use secrets::{KeyringStore, MemorySecretStore, SecretError, SecretStore};
pub use types::*;
pub use usage::{CallContext, RunStepUsage, UsageBreakdown, UsageGroup, UsageSummary};
