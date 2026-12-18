//! The service the rest of AmericanAI talks to.

mod research;

use crate::audit::{AuditKind, AuditOutcome, AuditRecord, AuditRepo};
use crate::cache::CacheRepo;
use crate::document::WebDocument;
use crate::extract::extract;
use crate::fetch::{FetchRequest, FetchTrace, FetchedResponse, Fetcher};
use crate::provenance::PolicyDecision;
use crate::rules::{DomainRule, DomainRuleRepo, RuleAction, RuleScope};
use crate::search::{
    CostModel, NoSecrets, SearchProvider, SearchQuery, SearchResponse, SecretLookup,
};
use crate::session::SessionRepo;
use crate::ssrf::{Resolver, SystemResolver};
use crate::types::{BrowserConfig, RequestContext, SessionId};
use crate::{BrowserError, BrowserResult};
use aai_core::EventBus;
use aai_storage::Db;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use uuid::Uuid;

/// A registered search provider and how it is paid for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderInfo {
    pub name: String,
    pub cost_model: CostModel,
}

pub struct BrowserServiceBuilder {
    db: Db,
    bus: EventBus,
    config: BrowserConfig,
    resolver: Arc<dyn Resolver>,
    secrets: Arc<dyn SecretLookup>,
    providers: Vec<Arc<dyn SearchProvider>>,
}

impl BrowserServiceBuilder {
    /// Replace the system DNS resolver (tests, or a host-provided resolver).
    pub fn resolver(mut self, resolver: Arc<dyn Resolver>) -> Self {
        self.resolver = resolver;
        self
    }

    /// Where search API keys come from. Without this, providers needing a key fail with `MissingSecret`.
    pub fn secrets(mut self, secrets: Arc<dyn SecretLookup>) -> Self {
        self.secrets = secrets;
        self
    }

    /// Register a search provider. The first one registered is the default.
    pub fn search_provider(mut self, provider: Arc<dyn SearchProvider>) -> Self {
        self.providers.push(provider);
        self
    }

    pub fn build(self) -> BrowserResult<BrowserService> {
        let pool = self.db.pool().clone();
        let fetcher = Fetcher::new(
            self.config,
            self.resolver,
            Some(CacheRepo::new(pool.clone())),
        )?;
        Ok(BrowserService {
            rules: DomainRuleRepo::new(pool.clone()),
            audit: AuditRepo::new(pool.clone()),
            sessions: SessionRepo::new(pool.clone()),
            cache: CacheRepo::new(pool),
            db: self.db,
            bus: self.bus,
            fetcher,
            secrets: self.secrets,
            providers: Arc::new(self.providers),
            session_locks: Arc::new(Mutex::new(HashMap::new())),
        })
    }
}

#[derive(Clone)]
pub struct BrowserService {
    db: Db,
    bus: EventBus,
    fetcher: Fetcher,
    rules: DomainRuleRepo,
    audit: AuditRepo,
    sessions: SessionRepo,
    cache: CacheRepo,
    secrets: Arc<dyn SecretLookup>,
    providers: Arc<Vec<Arc<dyn SearchProvider>>>,
    /// Fetches within one session run one at a time so its budget cannot be overdrawn by concurrency.
    session_locks: Arc<Mutex<HashMap<SessionId, Arc<tokio::sync::Mutex<()>>>>>,
}

impl BrowserService {
    /// A service with the system resolver, no secrets and no search provider.
    pub fn new(db: Db, bus: EventBus, config: BrowserConfig) -> BrowserResult<Self> {
        Self::builder(db, bus, config).build()
    }

    pub fn builder(db: Db, bus: EventBus, config: BrowserConfig) -> BrowserServiceBuilder {
        BrowserServiceBuilder {
            db,
            bus,
            config,
            resolver: Arc::new(SystemResolver),
            secrets: Arc::new(NoSecrets),
            providers: Vec::new(),
        }
    }

    pub fn config(&self) -> &BrowserConfig {
        self.fetcher.config()
    }

    pub fn db(&self) -> &Db {
        &self.db
    }

    /// The bus handed in at construction. Nothing is published on it yet:
    /// `aai_core::EventKind` has no web-research variants (see the README).
    pub fn event_bus(&self) -> &EventBus {
        &self.bus
    }

    // ---- fetch and extract -------------------------------------------------

    /// Fetch a URL under policy and return the raw response. Audited.
    pub async fn fetch_raw(
        &self,
        ctx: &RequestContext,
        req: &FetchRequest,
    ) -> BrowserResult<FetchedResponse> {
        self.audited_fetch(ctx, None, req)
            .await
            .map(|(resp, _)| resp)
    }

    /// Fetch a URL under policy and extract it into a [`WebDocument`]. Audited.
    pub async fn fetch(
        &self,
        ctx: &RequestContext,
        req: &FetchRequest,
    ) -> BrowserResult<WebDocument> {
        self.audited_fetch(ctx, None, req).await.map(|(_, doc)| doc)
    }

    /// Extract a document from a response obtained with [`Self::fetch_raw`]. Pure.
    pub fn extract(&self, resp: &FetchedResponse) -> BrowserResult<WebDocument> {
        extract(resp)
    }

    async fn audited_fetch(
        &self,
        ctx: &RequestContext,
        session_id: Option<SessionId>,
        req: &FetchRequest,
    ) -> BrowserResult<(FetchedResponse, WebDocument)> {
        let started = Instant::now();
        let at = crate::types::now();
        let mut trace = FetchTrace::default();
        let result = match self.rules.applicable(&ctx.scope).await {
            Ok(rules) => match self.fetcher.fetch(req, &rules, &mut trace).await {
                Ok(resp) => extract(&resp).map(|doc| (resp, doc)),
                Err(e) => Err(e),
            },
            Err(e) => Err(e),
        };
        let outcome = match &result {
            Ok((resp, _)) if resp.provenance.cache_hit => AuditOutcome::CacheHit,
            Ok(_) => AuditOutcome::Ok,
            Err(e) if e.is_policy_block() => AuditOutcome::Blocked,
            Err(_) => AuditOutcome::Error,
        };
        let record = AuditRecord {
            id: Uuid::now_v7().to_string(),
            at,
            kind: AuditKind::Fetch,
            actor: ctx.actor.clone(),
            scope: ctx.scope.clone(),
            session_id,
            target: req.url.clone(),
            final_url: trace.final_url.clone(),
            outcome,
            status: trace.status,
            bytes: trace.bytes,
            duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            decisions: trace.decisions,
            error: result.as_ref().err().map(|e| e.to_string()),
        };
        self.write_audit(record, result).await
    }

    /// Persist the audit record. A fetch that cannot be audited does not
    /// succeed; if the operation already failed, its own error is returned and
    /// the audit failure is logged.
    async fn write_audit<T>(
        &self,
        record: AuditRecord,
        result: BrowserResult<T>,
    ) -> BrowserResult<T> {
        match (self.audit.insert(&record).await, result) {
            (Ok(()), result) => result,
            (Err(audit_err), Ok(_)) => Err(audit_err),
            (Err(audit_err), Err(e)) => {
                tracing::error!(error = %audit_err, target = %record.target, "failed to write browser audit record");
                Err(e)
            }
        }
    }

    pub async fn audit_recent(&self, limit: i64) -> BrowserResult<Vec<AuditRecord>> {
        self.audit.recent(limit).await
    }

    pub async fn audit_for_session(&self, id: SessionId) -> BrowserResult<Vec<AuditRecord>> {
        self.audit.for_session(id).await
    }

    // ---- cache -------------------------------------------------------------

    /// Remove every cached response. Returns how many were removed.
    pub async fn clear_cache(&self) -> BrowserResult<u64> {
        self.cache.clear().await
    }

    /// Remove cached responses whose TTL has passed. Returns how many were removed.
    pub async fn purge_expired_cache(&self) -> BrowserResult<u64> {
        self.cache.purge_expired_before(crate::types::now()).await
    }

    // ---- domain rules ------------------------------------------------------

    pub async fn add_domain_rule(
        &self,
        scope: RuleScope,
        pattern: &str,
        action: RuleAction,
        created_by: &str,
    ) -> BrowserResult<DomainRule> {
        self.rules.add(scope, pattern, action, created_by).await
    }

    pub async fn remove_domain_rule(&self, id: &str) -> BrowserResult<bool> {
        self.rules.remove(id).await
    }

    pub async fn list_domain_rules(&self) -> BrowserResult<Vec<DomainRule>> {
        self.rules.list().await
    }

    // ---- search ------------------------------------------------------------

    pub fn search_providers(&self) -> Vec<ProviderInfo> {
        self.providers
            .iter()
            .map(|p| ProviderInfo {
                name: p.name().to_string(),
                cost_model: p.cost_model(),
            })
            .collect()
    }

    /// Search with the default (first registered) provider. Audited.
    pub async fn search(
        &self,
        ctx: &RequestContext,
        query: &SearchQuery,
    ) -> BrowserResult<SearchResponse> {
        self.audited_search(ctx, None, None, query).await
    }

    /// Search with a named provider. Audited.
    pub async fn search_with(
        &self,
        ctx: &RequestContext,
        provider: &str,
        query: &SearchQuery,
    ) -> BrowserResult<SearchResponse> {
        self.audited_search(ctx, None, Some(provider), query).await
    }

    async fn audited_search(
        &self,
        ctx: &RequestContext,
        session_id: Option<SessionId>,
        provider: Option<&str>,
        query: &SearchQuery,
    ) -> BrowserResult<SearchResponse> {
        let started = Instant::now();
        let at = crate::types::now();
        let mut decisions = Vec::new();
        let chosen = match provider {
            Some(name) => self
                .providers
                .iter()
                .find(|p| p.name() == name)
                .ok_or_else(|| {
                    if self.providers.is_empty() {
                        BrowserError::NoSearchProvider
                    } else {
                        BrowserError::Invalid(format!("search provider {name:?} is not configured"))
                    }
                }),
            None => self.providers.first().ok_or(BrowserError::NoSearchProvider),
        };
        let result = match chosen {
            Ok(p) => {
                decisions.push(PolicyDecision::new("search_provider", "selected", p.name()));
                p.search(query, self.secrets.as_ref()).await
            }
            Err(e) => {
                decisions.push(PolicyDecision::new(
                    "search_provider",
                    "unavailable",
                    e.to_string(),
                ));
                Err(e)
            }
        };
        let record = AuditRecord {
            id: Uuid::now_v7().to_string(),
            at,
            kind: AuditKind::Search,
            actor: ctx.actor.clone(),
            scope: ctx.scope.clone(),
            session_id,
            target: query.query.clone(),
            final_url: None,
            outcome: if result.is_ok() {
                AuditOutcome::Ok
            } else {
                AuditOutcome::Error
            },
            status: None,
            bytes: 0,
            duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            decisions,
            error: result.as_ref().err().map(|e| e.to_string()),
        };
        self.write_audit(record, result).await
    }
}
