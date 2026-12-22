//! AmericanAI web research layer.
//!
//! How AI employees read the public web: guarded fetching, search through
//! provider APIs, extraction into readable documents, and persisted research
//! sessions with citable sources. Every byte that comes back is untrusted
//! input and is typed, wrapped and audited as such.
//!
//! Entry point: [`BrowserService`]. See the crate README for the security
//! model, the boundaries (no authenticated browsing, by construction) and what
//! was verified against provider documentation.

mod audit;
mod cache;
mod document;
mod error;
mod extract;
mod fetch;
/// The shared detector ([`aai_security::injection`]), under its old name.
pub use aai_security::injection;
mod provenance;
mod ratelimit;
pub mod robots;
mod rules;
pub mod search;
mod service;
mod session;
pub mod ssrf;
mod types;

pub use audit::{AuditKind, AuditOutcome, AuditRecord, AuditRepo};
pub use cache::{CacheEntry, CacheRepo};
pub use document::{
    BLOCK_CLOSE, BLOCK_OPEN, CLOSING, ContextOptions, DocumentKind, ModelContext, PREAMBLE, Trust,
    WebDocument, neutralise, render_untrusted, untrusted_block_content,
};
pub use error::{BrowserError, BrowserResult, BudgetKind};
pub use extract::{Chunk, Heading, Link, StrippedReport, chunk_markdown, estimate_tokens, extract};
pub use fetch::{FetchRequest, FetchTrace, FetchedResponse, Fetcher, RobotsOverride};
pub use injection::{InjectionCategory, InjectionWarning, WarningLocation};
pub use provenance::{
    CacheStatus, PolicyDecision, Provenance, RedirectHop, RobotsOutcome, canonical_url,
};
pub use rules::{DomainRule, DomainRuleRepo, DomainRuleSet, RuleAction, RuleScope};
pub use search::{
    BraveSearch, CostModel, NoSecrets, SafeSearch, SearchProvider, SearchQuery, SearchResponse,
    SearchResult, SearxngSearch, SecretLookup, TimeRange,
};
pub use service::{BrowserService, BrowserServiceBuilder, ProviderInfo};
pub use session::{
    Citation, Excerpt, PageVisit, ResearchSession, SessionBudget, SessionQuery, SessionRepo,
    Source, slice_chars,
};
pub use ssrf::{BlockReason, NetworkPolicy, PinnedTarget, Resolver, SystemResolver};
pub use types::{
    BrowserConfig, CacheConfig, DEFAULT_ROBOTS_TOKEN, DEFAULT_USER_AGENT, FetchLimits,
    LEGACY_ROBOTS_TOKEN, RateConfig,
    RequestContext, RobotsMode, Scope, SessionId, SourceId, sha256_hex,
};
