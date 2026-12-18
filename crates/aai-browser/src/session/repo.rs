//! Persistence of research sessions, their queries, pages, sources and excerpts.

use crate::audit::AuditOutcome;
use crate::types::{Scope, SessionId, SourceId};
use crate::{BrowserError, BrowserResult};
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use super::{Citation, Excerpt, PageVisit, ResearchSession, SessionBudget, SessionQuery, Source};

#[derive(Clone)]
pub struct SessionRepo {
    pool: SqlitePool,
}

fn int(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

impl SessionRepo {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn create(
        &self,
        scope: &Scope,
        created_by: &str,
        question: &str,
        budget: SessionBudget,
    ) -> BrowserResult<ResearchSession> {
        if question.trim().is_empty() {
            return Err(BrowserError::Invalid(
                "a research session needs a question".into(),
            ));
        }
        if budget.max_pages == 0 || budget.max_bytes == 0 || budget.max_duration.is_zero() {
            return Err(BrowserError::Invalid(
                "session budget limits must be greater than zero".into(),
            ));
        }
        let s = ResearchSession {
            id: SessionId::new(),
            scope: scope.clone(),
            created_by: created_by.to_string(),
            question: question.trim().to_string(),
            budget,
            pages_used: 0,
            bytes_used: 0,
            created_at: crate::types::now(),
            closed_at: None,
        };
        sqlx::query(
            "INSERT INTO browser_sessions (id, company_id, employee_id, created_by, question, budget, max_pages, pages_used, bytes_used, created_at)
             VALUES (?,?,?,?,?,?,?,0,0,?)",
        )
        .bind(s.id.to_string())
        .bind(&s.scope.company_id)
        .bind(&s.scope.employee_id)
        .bind(&s.created_by)
        .bind(&s.question)
        .bind(serde_json::to_string(&s.budget)?)
        .bind(i64::from(s.budget.max_pages))
        .bind(ts(s.created_at))
        .execute(&self.pool)
        .await?;
        Ok(s)
    }

    pub async fn get(&self, id: SessionId) -> BrowserResult<Option<ResearchSession>> {
        let row = sqlx::query(
            "SELECT id, company_id, employee_id, created_by, question, budget, pages_used, bytes_used, created_at, closed_at
             FROM browser_sessions WHERE id=?",
        )
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| session_from_row(&r)).transpose()?)
    }

    pub async fn require(&self, id: SessionId) -> BrowserResult<ResearchSession> {
        self.get(id)
            .await?
            .ok_or_else(|| BrowserError::SessionNotFound(id.to_string()))
    }

    /// Sessions of a company, newest first.
    pub async fn list_for_company(
        &self,
        company_id: &str,
        limit: i64,
    ) -> BrowserResult<Vec<ResearchSession>> {
        let rows = sqlx::query(
            "SELECT id, company_id, employee_id, created_by, question, budget, pages_used, bytes_used, created_at, closed_at
             FROM browser_sessions WHERE company_id=? ORDER BY created_at DESC, id DESC LIMIT ?",
        )
        .bind(company_id)
        .bind(limit.clamp(1, 1000))
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .iter()
            .map(session_from_row)
            .collect::<Result<Vec<_>, _>>()?)
    }

    /// Close a session. Closing twice is a no-op. Returns the session.
    pub async fn close(&self, id: SessionId) -> BrowserResult<ResearchSession> {
        sqlx::query("UPDATE browser_sessions SET closed_at=? WHERE id=? AND closed_at IS NULL")
            .bind(ts(crate::types::now()))
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        self.require(id).await
    }

    /// Atomically take one page from the budget. `false` when none are left or the session is closed.
    pub async fn reserve_page(&self, id: SessionId) -> BrowserResult<bool> {
        let r = sqlx::query("UPDATE browser_sessions SET pages_used = pages_used + 1 WHERE id=? AND closed_at IS NULL AND pages_used < max_pages")
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn add_bytes(&self, id: SessionId, bytes: u64) -> BrowserResult<()> {
        sqlx::query("UPDATE browser_sessions SET bytes_used = bytes_used + ? WHERE id=?")
            .bind(int(bytes))
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn record_query(
        &self,
        id: SessionId,
        query: &str,
        provider: &str,
        result_count: u32,
    ) -> BrowserResult<SessionQuery> {
        let q = SessionQuery {
            id: Uuid::now_v7().to_string(),
            session_id: id,
            query: query.to_string(),
            provider: provider.to_string(),
            result_count,
            at: crate::types::now(),
        };
        sqlx::query("INSERT INTO browser_session_queries (id, session_id, query, provider, result_count, at) VALUES (?,?,?,?,?,?)")
            .bind(&q.id)
            .bind(id.to_string())
            .bind(&q.query)
            .bind(&q.provider)
            .bind(i64::from(q.result_count))
            .bind(ts(q.at))
            .execute(&self.pool)
            .await?;
        Ok(q)
    }

    pub async fn queries(&self, id: SessionId) -> BrowserResult<Vec<SessionQuery>> {
        let rows = sqlx::query("SELECT id, query, provider, result_count, at FROM browser_session_queries WHERE session_id=? ORDER BY at, id")
            .bind(id.to_string())
            .fetch_all(&self.pool)
            .await?;
        let mut out = Vec::with_capacity(rows.len());
        for r in &rows {
            out.push(SessionQuery {
                id: r.get("id"),
                session_id: id,
                query: r.get("query"),
                provider: r.get("provider"),
                result_count: u32::try_from(r.get::<i64, _>("result_count")).unwrap_or(0),
                at: parse_ts(r.get("at"))?,
            });
        }
        Ok(out)
    }

    pub async fn record_page(
        &self,
        id: SessionId,
        url: &str,
        canonical_url: &str,
        outcome: AuditOutcome,
        status: Option<u16>,
        bytes: u64,
    ) -> BrowserResult<()> {
        sqlx::query("INSERT INTO browser_session_pages (id, session_id, url, canonical_url, outcome, status, bytes, at) VALUES (?,?,?,?,?,?,?,?)")
            .bind(Uuid::now_v7().to_string())
            .bind(id.to_string())
            .bind(url)
            .bind(canonical_url)
            .bind(outcome.as_str())
            .bind(status.map(i64::from))
            .bind(int(bytes))
            .bind(ts(crate::types::now()))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn pages(&self, id: SessionId) -> BrowserResult<Vec<PageVisit>> {
        let rows = sqlx::query("SELECT id, url, canonical_url, outcome, status, bytes, at FROM browser_session_pages WHERE session_id=? ORDER BY at, id")
            .bind(id.to_string())
            .fetch_all(&self.pool)
            .await?;
        let mut out = Vec::with_capacity(rows.len());
        for r in &rows {
            let outcome: String = r.get("outcome");
            let status: Option<i64> = r.get("status");
            out.push(PageVisit {
                id: r.get("id"),
                session_id: id,
                url: r.get("url"),
                canonical_url: r.get("canonical_url"),
                outcome: match outcome.as_str() {
                    "ok" => AuditOutcome::Ok,
                    "cache_hit" => AuditOutcome::CacheHit,
                    "blocked" => AuditOutcome::Blocked,
                    "error" => AuditOutcome::Error,
                    other => {
                        return Err(StorageError::Corrupt(format!("page outcome {other:?}")).into());
                    }
                },
                status: status.and_then(|s| u16::try_from(s).ok()),
                bytes: u64::try_from(r.get::<i64, _>("bytes")).unwrap_or(0),
                at: parse_ts(r.get("at"))?,
            });
        }
        Ok(out)
    }

    /// Record (or refresh) the source for a canonical URL. One row per
    /// canonical URL per session, however many times the page is visited.
    pub async fn upsert_source(
        &self,
        id: SessionId,
        canonical_url: &str,
        url: &str,
        title: Option<&str>,
        accessed_at: DateTime<Utc>,
        content_hash: &str,
    ) -> BrowserResult<Source> {
        sqlx::query(
            "INSERT INTO browser_sources (id, session_id, canonical_url, url, title, accessed_at, content_hash) VALUES (?,?,?,?,?,?,?)
             ON CONFLICT (session_id, canonical_url) DO UPDATE SET
                url=excluded.url, title=excluded.title, accessed_at=excluded.accessed_at, content_hash=excluded.content_hash",
        )
        .bind(SourceId::new().to_string())
        .bind(id.to_string())
        .bind(canonical_url)
        .bind(url)
        .bind(title)
        .bind(ts(accessed_at))
        .bind(content_hash)
        .execute(&self.pool)
        .await?;
        self.source_by_canonical(id, canonical_url)
            .await?
            .ok_or_else(|| {
                StorageError::Corrupt(format!("source for {canonical_url} vanished after upsert"))
                    .into()
            })
    }

    pub async fn source_by_canonical(
        &self,
        id: SessionId,
        canonical_url: &str,
    ) -> BrowserResult<Option<Source>> {
        let row = sqlx::query(
            "SELECT id, session_id, canonical_url, url, title, accessed_at, content_hash FROM browser_sources WHERE session_id=? AND canonical_url=?",
        )
        .bind(id.to_string())
        .bind(canonical_url)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| source_from_row(&r)).transpose()?)
    }

    /// Sources in order of first access (ids are time-ordered).
    pub async fn sources(&self, id: SessionId) -> BrowserResult<Vec<Source>> {
        let rows = sqlx::query("SELECT id, session_id, canonical_url, url, title, accessed_at, content_hash FROM browser_sources WHERE session_id=? ORDER BY id")
            .bind(id.to_string())
            .fetch_all(&self.pool)
            .await?;
        Ok(rows
            .iter()
            .map(source_from_row)
            .collect::<Result<Vec<_>, _>>()?)
    }

    pub async fn add_excerpt(
        &self,
        source: &Source,
        text: &str,
        content_hash: &str,
        start_char: usize,
        end_char: usize,
    ) -> BrowserResult<Excerpt> {
        let e = Excerpt {
            id: Uuid::now_v7().to_string(),
            source_id: source.id,
            text: text.to_string(),
            content_hash: content_hash.to_string(),
            start_char,
            end_char,
            created_at: crate::types::now(),
        };
        sqlx::query("INSERT INTO browser_excerpts (id, source_id, text, content_hash, start_char, end_char, created_at) VALUES (?,?,?,?,?,?,?)")
            .bind(&e.id)
            .bind(e.source_id.to_string())
            .bind(&e.text)
            .bind(&e.content_hash)
            .bind(int(start_char as u64))
            .bind(int(end_char as u64))
            .bind(ts(e.created_at))
            .execute(&self.pool)
            .await?;
        Ok(e)
    }

    pub async fn excerpts(&self, source_id: SourceId) -> BrowserResult<Vec<Excerpt>> {
        let rows = sqlx::query("SELECT id, text, content_hash, start_char, end_char, created_at FROM browser_excerpts WHERE source_id=? ORDER BY id")
            .bind(source_id.to_string())
            .fetch_all(&self.pool)
            .await?;
        let mut out = Vec::with_capacity(rows.len());
        for r in &rows {
            out.push(Excerpt {
                id: r.get("id"),
                source_id,
                text: r.get("text"),
                content_hash: r.get("content_hash"),
                start_char: usize::try_from(r.get::<i64, _>("start_char")).unwrap_or(0),
                end_char: usize::try_from(r.get::<i64, _>("end_char")).unwrap_or(0),
                created_at: parse_ts(r.get("created_at"))?,
            });
        }
        Ok(out)
    }

    /// Every source of the session with its excerpts, numbered from 1.
    pub async fn citations(&self, id: SessionId) -> BrowserResult<Vec<Citation>> {
        let sources = self.sources(id).await?;
        let mut out = Vec::with_capacity(sources.len());
        for (i, source) in sources.into_iter().enumerate() {
            let excerpts = self.excerpts(source.id).await?;
            out.push(Citation {
                number: u32::try_from(i + 1).unwrap_or(u32::MAX),
                source,
                excerpts,
            });
        }
        Ok(out)
    }
}

fn session_from_row(r: &sqlx::sqlite::SqliteRow) -> Result<ResearchSession, StorageError> {
    let id: String = r.get("id");
    let closed: Option<String> = r.get("closed_at");
    Ok(ResearchSession {
        id: id
            .parse()
            .map_err(|_| StorageError::Corrupt(format!("session id {id:?}")))?,
        scope: Scope {
            company_id: r.get("company_id"),
            employee_id: r.get("employee_id"),
        },
        created_by: r.get("created_by"),
        question: r.get("question"),
        budget: serde_json::from_str(r.get("budget"))?,
        pages_used: u32::try_from(r.get::<i64, _>("pages_used")).unwrap_or(u32::MAX),
        bytes_used: u64::try_from(r.get::<i64, _>("bytes_used")).unwrap_or(0),
        created_at: parse_ts(r.get("created_at"))?,
        closed_at: closed.as_deref().map(parse_ts).transpose()?,
    })
}

fn source_from_row(r: &sqlx::sqlite::SqliteRow) -> Result<Source, StorageError> {
    let id: String = r.get("id");
    let session: String = r.get("session_id");
    Ok(Source {
        id: id
            .parse()
            .map_err(|_| StorageError::Corrupt(format!("source id {id:?}")))?,
        session_id: session
            .parse()
            .map_err(|_| StorageError::Corrupt(format!("session id {session:?}")))?,
        canonical_url: r.get("canonical_url"),
        url: r.get("url"),
        title: r.get("title"),
        accessed_at: parse_ts(r.get("accessed_at"))?,
        content_hash: r.get("content_hash"),
    })
}
