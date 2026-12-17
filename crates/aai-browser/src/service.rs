//! The service the rest of AmericanAI talks to.

use crate::audit::{AuditKind, AuditOutcome, AuditRecord, AuditRepo};
use crate::cache::CacheRepo;
use crate::document::WebDocument;
use crate::error::BudgetKind;
use crate::extract::extract;
use crate::fetch::{FetchRequest, FetchTrace, FetchedResponse, Fetcher};
use crate::provenance::{PolicyDecision, canonical_url};
use crate::rules::{DomainRule, DomainRuleRepo, RuleAction, RuleScope};
use crate::search::{
    CostModel, NoSecrets, SearchProvider, SearchQuery, SearchResponse, SecretLookup,
};
use crate::session::{
    Citation, Excerpt, PageVisit, ResearchSession, SessionBudget, SessionQuery, SessionRepo,
    Source, reservation_error, slice_chars,
};
use crate::ssrf::{Resolver, SystemResolver};
use crate::types::{BrowserConfig, RequestContext, SessionId};
use crate::{BrowserError, BrowserResult};
use aai_core::EventBus;
use aai_storage::Db;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use url::Url;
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

    // ---- research sessions -------------------------------------------------

    pub async fn start_session(
        &self,
        ctx: &RequestContext,
        question: &str,
        budget: SessionBudget,
    ) -> BrowserResult<ResearchSession> {
        self.sessions
            .create(&ctx.scope, &ctx.actor, question, budget)
            .await
    }

    pub async fn session(&self, id: SessionId) -> BrowserResult<ResearchSession> {
        self.sessions.require(id).await
    }

    pub async fn sessions_for_company(
        &self,
        company_id: &str,
        limit: i64,
    ) -> BrowserResult<Vec<ResearchSession>> {
        self.sessions.list_for_company(company_id, limit).await
    }

    pub async fn close_session(&self, id: SessionId) -> BrowserResult<ResearchSession> {
        let s = self.sessions.close(id).await?;
        self.session_locks
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&id);
        Ok(s)
    }

    fn session_lock(&self, id: SessionId) -> Arc<tokio::sync::Mutex<()>> {
        self.session_locks
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .entry(id)
            .or_default()
            .clone()
    }

    fn session_ctx(s: &ResearchSession) -> RequestContext {
        RequestContext {
            actor: s.created_by.clone(),
            scope: s.scope.clone(),
        }
    }

    /// Load an open session that still has time left.
    async fn open_session(&self, id: SessionId) -> BrowserResult<ResearchSession> {
        let s = self.sessions.require(id).await?;
        if s.closed_at.is_some() {
            return Err(BrowserError::SessionClosed(id.to_string()));
        }
        Ok(s)
    }

    /// Record a refusal made before any request was sent.
    async fn audit_budget_refusal(
        &self,
        s: &ResearchSession,
        kind: AuditKind,
        target: &str,
        err: BrowserError,
    ) -> BrowserError {
        let record = AuditRecord {
            id: Uuid::now_v7().to_string(),
            at: crate::types::now(),
            kind,
            actor: s.created_by.clone(),
            scope: s.scope.clone(),
            session_id: Some(s.id),
            target: target.to_string(),
            final_url: None,
            outcome: AuditOutcome::Blocked,
            status: None,
            bytes: 0,
            duration_ms: 0,
            decisions: vec![PolicyDecision::new("budget", "blocked", err.to_string())],
            error: Some(err.to_string()),
        };
        if let Err(audit_err) = self.audit.insert(&record).await {
            tracing::error!(error = %audit_err, target = %record.target, "failed to write browser audit record");
        }
        err
    }

    /// Fetch a page as part of a session: budget enforced, visit recorded,
    /// source registered (once per canonical URL).
    pub async fn session_fetch(
        &self,
        id: SessionId,
        req: &FetchRequest,
    ) -> BrowserResult<WebDocument> {
        let lock = self.session_lock(id);
        let _guard = lock.lock().await;
        let s = self.open_session(id).await?;
        let Some(time_left) = s.time_remaining(crate::types::now()) else {
            let limit = s.budget.max_duration.as_secs();
            return Err(self
                .audit_budget_refusal(
                    &s,
                    AuditKind::Fetch,
                    &req.url,
                    BrowserError::BudgetExceeded {
                        kind: BudgetKind::Time,
                        limit,
                    },
                )
                .await);
        };
        let bytes_left = s.bytes_remaining();
        if bytes_left == 0 {
            let err = BrowserError::BudgetExceeded {
                kind: BudgetKind::Bytes,
                limit: s.budget.max_bytes,
            };
            return Err(self
                .audit_budget_refusal(&s, AuditKind::Fetch, &req.url, err)
                .await);
        }
        if !self.sessions.reserve_page(id).await? {
            return Err(self
                .audit_budget_refusal(&s, AuditKind::Fetch, &req.url, reservation_error(&s))
                .await);
        }

        // The remaining budget tightens this request's own limits.
        let mut bounded = req.clone();
        let configured_max = self.config().limits.max_body_bytes;
        let wanted = req
            .max_body_bytes
            .map_or(configured_max, |m| m.min(configured_max));
        bounded.max_body_bytes = Some(wanted.min(bytes_left));
        bounded.timeout = Some(req.timeout.map_or(time_left, |t| t.min(time_left)));

        let result = self
            .audited_fetch(&Self::session_ctx(&s), Some(id), &bounded)
            .await;
        let result =
            match result {
                // The body limit that tripped was the budget's, not the configured one.
                Err(
                    BrowserError::BodyTooLarge { .. } | BrowserError::DecompressionLimit { .. },
                ) if bytes_left < wanted => Err(BrowserError::BudgetExceeded {
                    kind: BudgetKind::Bytes,
                    limit: s.budget.max_bytes,
                }),
                Err(BrowserError::Timeout { .. })
                    if s.time_remaining(crate::types::now()).is_none() =>
                {
                    Err(BrowserError::BudgetExceeded {
                        kind: BudgetKind::Time,
                        limit: s.budget.max_duration.as_secs(),
                    })
                }
                other => other,
            };

        let canonical = Url::parse(req.url.trim())
            .map(|u| canonical_url(&u))
            .unwrap_or_else(|_| req.url.clone());
        match &result {
            Ok((resp, doc)) => {
                let p = &resp.provenance;
                let outcome = if p.cache_hit {
                    AuditOutcome::CacheHit
                } else {
                    AuditOutcome::Ok
                };
                self.sessions
                    .record_page(id, &req.url, &canonical, outcome, Some(p.status), p.bytes)
                    .await?;
                self.sessions.add_bytes(id, p.bytes).await?;
                self.sessions
                    .upsert_source(
                        id,
                        &canonical,
                        &p.final_url,
                        doc.title.as_deref(),
                        crate::types::now(),
                        &p.content_hash,
                    )
                    .await?;
            }
            Err(e) => {
                let outcome =
                    if e.is_policy_block() || matches!(e, BrowserError::BudgetExceeded { .. }) {
                        AuditOutcome::Blocked
                    } else {
                        AuditOutcome::Error
                    };
                let status = match e {
                    BrowserError::HttpStatus { status, .. } => Some(*status),
                    _ => None,
                };
                self.sessions
                    .record_page(id, &req.url, &canonical, outcome, status, 0)
                    .await?;
            }
        }
        result.map(|(_, doc)| doc)
    }

    /// Search as part of a session (default provider). The query is recorded.
    pub async fn session_search(
        &self,
        id: SessionId,
        query: &SearchQuery,
    ) -> BrowserResult<SearchResponse> {
        let s = self.open_session(id).await?;
        if s.time_remaining(crate::types::now()).is_none() {
            let err = BrowserError::BudgetExceeded {
                kind: BudgetKind::Time,
                limit: s.budget.max_duration.as_secs(),
            };
            return Err(self
                .audit_budget_refusal(&s, AuditKind::Search, &query.query, err)
                .await);
        }
        let resp = self
            .audited_search(&Self::session_ctx(&s), Some(id), None, query)
            .await?;
        self.sessions
            .record_query(
                id,
                &query.query,
                &resp.provider,
                u32::try_from(resp.results.len()).unwrap_or(u32::MAX),
            )
            .await?;
        Ok(resp)
    }

    /// Record `doc.text[start_char..end_char]` (character offsets, end
    /// exclusive) as an excerpt of `doc`'s source in this session. The source
    /// is registered if the document was fetched outside the session.
    pub async fn add_excerpt(
        &self,
        id: SessionId,
        doc: &WebDocument,
        start_char: usize,
        end_char: usize,
    ) -> BrowserResult<Excerpt> {
        self.open_session(id).await?;
        let text = slice_chars(&doc.text, start_char, end_char).ok_or_else(|| {
            BrowserError::Invalid(format!(
                "excerpt range {start_char}..{end_char} is not inside the document text"
            ))
        })?;
        let canonical = Url::parse(&doc.provenance.requested_url)
            .map(|u| canonical_url(&u))
            .unwrap_or_else(|_| doc.provenance.requested_url.clone());
        let source = match self.sessions.source_by_canonical(id, &canonical).await? {
            Some(s) => s,
            None => {
                self.sessions
                    .upsert_source(
                        id,
                        &canonical,
                        &doc.provenance.final_url,
                        doc.title.as_deref(),
                        doc.provenance.fetched_at,
                        &doc.provenance.content_hash,
                    )
                    .await?
            }
        };
        self.sessions
            .add_excerpt(
                &source,
                text,
                &doc.provenance.content_hash,
                start_char,
                end_char,
            )
            .await
    }

    /// Record the first occurrence of `quote` in `doc.text` as an excerpt.
    /// Fails if the document does not contain it verbatim.
    pub async fn quote(
        &self,
        id: SessionId,
        doc: &WebDocument,
        quote: &str,
    ) -> BrowserResult<Excerpt> {
        if quote.is_empty() {
            return Err(BrowserError::Invalid("quote is empty".into()));
        }
        let byte = doc.text.find(quote).ok_or_else(|| {
            BrowserError::Invalid("the quoted text does not appear verbatim in the document".into())
        })?;
        let start = doc.text[..byte].chars().count();
        self.add_excerpt(id, doc, start, start + quote.chars().count())
            .await
    }

    pub async fn sources(&self, id: SessionId) -> BrowserResult<Vec<Source>> {
        self.sessions.require(id).await?;
        self.sessions.sources(id).await
    }

    pub async fn session_queries(&self, id: SessionId) -> BrowserResult<Vec<SessionQuery>> {
        self.sessions.require(id).await?;
        self.sessions.queries(id).await
    }

    pub async fn session_pages(&self, id: SessionId) -> BrowserResult<Vec<PageVisit>> {
        self.sessions.require(id).await?;
        self.sessions.pages(id).await
    }

    /// Every source of the session with its excerpts, numbered from 1 in order of first access.
    pub async fn citations(&self, id: SessionId) -> BrowserResult<Vec<Citation>> {
        self.sessions.require(id).await?;
        self.sessions.citations(id).await
    }

    /// The citations as a markdown reference list.
    pub async fn citations_markdown(&self, id: SessionId) -> BrowserResult<String> {
        Ok(self
            .citations(id)
            .await?
            .iter()
            .map(Citation::to_markdown)
            .collect::<Vec<_>>()
            .join("\n"))
    }
}
