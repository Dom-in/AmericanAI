//! Research sessions: budgeted fetches and searches, excerpts, quotes and citations.

use super::BrowserService;
use crate::audit::{AuditKind, AuditOutcome, AuditRecord};
use crate::document::WebDocument;
use crate::error::BudgetKind;
use crate::fetch::FetchRequest;
use crate::provenance::{PolicyDecision, canonical_url};
use crate::search::{SearchQuery, SearchResponse};
use crate::session::{
    Citation, Excerpt, PageVisit, ResearchSession, SessionBudget, SessionQuery, Source,
    reservation_error, slice_chars,
};
use crate::types::{RequestContext, SessionId};
use crate::{BrowserError, BrowserResult};
use std::sync::Arc;
use url::Url;
use uuid::Uuid;

impl BrowserService {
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

    pub(super) fn session_lock(&self, id: SessionId) -> Arc<tokio::sync::Mutex<()>> {
        self.session_locks
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .entry(id)
            .or_default()
            .clone()
    }

    pub(super) fn session_ctx(s: &ResearchSession) -> RequestContext {
        RequestContext {
            actor: s.created_by.clone(),
            scope: s.scope.clone(),
        }
    }

    /// Load an open session that still has time left.
    pub(super) async fn open_session(&self, id: SessionId) -> BrowserResult<ResearchSession> {
        let s = self.sessions.require(id).await?;
        if s.closed_at.is_some() {
            return Err(BrowserError::SessionClosed(id.to_string()));
        }
        Ok(s)
    }

    /// Record a refusal made before any request was sent.
    pub(super) async fn audit_budget_refusal(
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
