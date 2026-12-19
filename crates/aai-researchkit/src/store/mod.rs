//! SQLite persistence of research notebooks (migration 0048).
//!
//! Every write that reads first (next number, duplicate lookup, existence of
//! a linked row) runs in one `BEGIN IMMEDIATE` transaction, so two calls for
//! the same notebook cannot take the same number or race a duplicate check.

mod rows;
mod sql;
mod types;

pub use types::{NewSource, NotebookScope, SourceOutcome};

use crate::error::ResearchError;
use crate::model::*;
use aai_storage::ts;
use chrono::Utc;
use sqlx::{Sqlite, SqlitePool, Transaction};

#[derive(Clone)]
pub struct NotebookStore {
    pool: SqlitePool,
}

impl NotebookStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    async fn begin(&self) -> Result<Transaction<'static, Sqlite>, ResearchError> {
        Ok(self.pool.begin_with("BEGIN IMMEDIATE").await?)
    }

    /// Create the notebook if needed (inside `tx`) and touch it.
    async fn touch(
        tx: &mut Transaction<'static, Sqlite>,
        scope: &NotebookScope,
        now: &str,
    ) -> Result<(), ResearchError> {
        sqlx::query(sql::UPSERT_NOTEBOOK)
            .bind(&scope.id)
            .bind(&scope.company_id)
            .bind(&scope.task_id)
            .bind(&scope.run_id)
            .bind(&scope.employee_id)
            .bind(now)
            .bind(now)
            .execute(&mut **tx)
            .await?;
        Ok(())
    }

    /// The next number in a table, refusing when the notebook's cap is reached.
    async fn next_seq(
        tx: &mut Transaction<'static, Sqlite>,
        query: &'static str,
        scope: &NotebookScope,
        cap: i64,
        what: &str,
    ) -> Result<i64, ResearchError> {
        let (count, next): (i64, i64) = sqlx::query_as(query)
            .bind(&scope.id)
            .fetch_one(&mut **tx)
            .await?;
        if count >= cap {
            return Err(ResearchError::Limit(format!(
                "this notebook already holds {count} {what}, the limit; reuse existing ones"
            )));
        }
        Ok(next)
    }

    pub async fn add_question(
        &self,
        scope: &NotebookScope,
        text: &str,
    ) -> Result<Question, ResearchError> {
        let text = clean_text(text, MAX_STATEMENT_CHARS, "question")?;
        let now = ts(Utc::now());
        let mut tx = self.begin().await?;
        Self::touch(&mut tx, scope, &now).await?;
        let seq = Self::next_seq(
            &mut tx,
            sql::NEXT_QUESTION,
            scope,
            MAX_QUESTIONS,
            "questions",
        )
        .await?;
        sqlx::query(sql::INSERT_QUESTION)
            .bind(&scope.id)
            .bind(seq)
            .bind(&text)
            .bind(&now)
            .bind(&now)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(Question {
            seq,
            text,
            status: QuestionStatus::Open,
            resolution: None,
        })
    }

    pub async fn set_question_status(
        &self,
        scope: &NotebookScope,
        seq: i64,
        status: QuestionStatus,
        resolution: Option<&str>,
    ) -> Result<Question, ResearchError> {
        let resolution = clean_opt(resolution, MAX_STATEMENT_CHARS, "resolution")?;
        if status == QuestionStatus::Unresolvable && resolution.is_none() {
            return Err(ResearchError::invalid(
                "say why the question cannot be resolved (resolution)",
            ));
        }
        let now = ts(Utc::now());
        let mut tx = self.begin().await?;
        let done = sqlx::query(sql::UPDATE_QUESTION)
            .bind(status.as_str())
            .bind(&resolution)
            .bind(&now)
            .bind(&scope.id)
            .bind(seq)
            .execute(&mut *tx)
            .await?;
        if done.rows_affected() == 0 {
            return Err(ResearchError::not_found(
                "question",
                Kind::Question.label(seq),
            ));
        }
        let row = sqlx::query(sql::SELECT_QUESTION)
            .bind(&scope.id)
            .bind(seq)
            .fetch_one(&mut *tx)
            .await?;
        let q = rows::question(&row)?;
        Self::touch(&mut tx, scope, &now).await?;
        tx.commit().await?;
        Ok(q)
    }

    /// Record a source, or refresh it when its normalised URL is already
    /// recorded. A source whose content hash matches an earlier source is
    /// kept but linked to it (`duplicate_of`).
    pub async fn add_source(
        &self,
        scope: &NotebookScope,
        new: NewSource,
    ) -> Result<(Source, SourceOutcome), ResearchError> {
        let normalized = crate::url_norm::normalise_url(&new.url)?;
        let now = ts(Utc::now());
        let mut tx = self.begin().await?;
        Self::touch(&mut tx, scope, &now).await?;
        let existing = sqlx::query(sql::SELECT_SOURCE_BY_URL)
            .bind(&scope.id)
            .bind(&normalized)
            .fetch_optional(&mut *tx)
            .await?;
        let (seq, outcome) = match existing {
            Some(row) => {
                let old = rows::source(&row)?;
                sqlx::query(sql::REFRESH_SOURCE)
                    .bind(ts(new.accessed_at))
                    .bind(new.status.as_str())
                    .bind(&new.content_hash)
                    .bind(&new.publisher)
                    .bind(&new.reliability_note)
                    .bind(&new.published_at)
                    .bind(&now)
                    .bind(&scope.id)
                    .bind(old.seq)
                    .execute(&mut *tx)
                    .await?;
                (old.seq, SourceOutcome::Refreshed)
            }
            None => {
                let seq = Self::next_seq(&mut tx, sql::NEXT_SOURCE, scope, MAX_SOURCES, "sources")
                    .await?;
                sqlx::query(sql::INSERT_SOURCE)
                    .bind(&scope.id)
                    .bind(seq)
                    .bind(new.url.trim())
                    .bind(&normalized)
                    .bind(&new.title)
                    .bind(&new.publisher)
                    .bind(new.source_type.as_str())
                    .bind(&new.reliability_note)
                    .bind(&new.published_at)
                    .bind(ts(new.accessed_at))
                    .bind(&new.content_hash)
                    .bind(new.status.as_str())
                    .bind(None::<i64>)
                    .bind(&now)
                    .bind(&now)
                    .execute(&mut *tx)
                    .await?;
                (seq, SourceOutcome::Added)
            }
        };
        let hash: Option<String> = sqlx::query(sql::SELECT_SOURCE)
            .bind(&scope.id)
            .bind(seq)
            .fetch_one(&mut *tx)
            .await
            .map_err(ResearchError::from)
            .and_then(|row| rows::source(&row))?
            .content_hash;
        let duplicate_of: Option<i64> = match &hash {
            Some(h) => {
                sqlx::query_scalar(sql::SELECT_FIRST_WITH_HASH)
                    .bind(&scope.id)
                    .bind(h)
                    .bind(seq)
                    .fetch_optional(&mut *tx)
                    .await?
            }
            None => None,
        };
        // Only a later source points at an earlier one, so the earliest copy
        // stays canonical.
        let duplicate_of = duplicate_of.filter(|d| *d < seq);
        sqlx::query(sql::SET_DUPLICATE_OF)
            .bind(duplicate_of)
            .bind(&scope.id)
            .bind(seq)
            .execute(&mut *tx)
            .await?;
        let row = sqlx::query(sql::SELECT_SOURCE)
            .bind(&scope.id)
            .bind(seq)
            .fetch_one(&mut *tx)
            .await?;
        let source = rows::source(&row)?;
        tx.commit().await?;
        Ok((source, outcome))
    }

    pub async fn add_quote(
        &self,
        scope: &NotebookScope,
        source_seq: i64,
        excerpt: &str,
        location: Option<&str>,
    ) -> Result<Quote, ResearchError> {
        let excerpt = clean_text(excerpt, MAX_EXCERPT_CHARS, "excerpt")?;
        let location = clean_opt(location, MAX_LABEL_CHARS, "location")?;
        let now = ts(Utc::now());
        let mut tx = self.begin().await?;
        let found = sqlx::query(sql::SELECT_SOURCE)
            .bind(&scope.id)
            .bind(source_seq)
            .fetch_optional(&mut *tx)
            .await?;
        if found.is_none() {
            return Err(ResearchError::not_found(
                "source",
                Kind::Source.label(source_seq),
            ));
        }
        Self::touch(&mut tx, scope, &now).await?;
        let seq = Self::next_seq(&mut tx, sql::NEXT_QUOTE, scope, MAX_QUOTES, "quotes").await?;
        sqlx::query(sql::INSERT_QUOTE)
            .bind(&scope.id)
            .bind(seq)
            .bind(source_seq)
            .bind(&excerpt)
            .bind(&location)
            .bind(&now)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(Quote {
            seq,
            source_seq,
            excerpt,
            location,
        })
    }

    /// Record a claim. A fact must rest on at least one quote; an inference
    /// or uncertain claim may have none yet (it is then listed as unsupported).
    pub async fn add_claim(
        &self,
        scope: &NotebookScope,
        text: &str,
        kind: ClaimKind,
        question_seq: Option<i64>,
        quote_seqs: &[i64],
    ) -> Result<Claim, ResearchError> {
        let text = clean_text(text, MAX_STATEMENT_CHARS, "claim")?;
        let mut quotes: Vec<i64> = quote_seqs.to_vec();
        quotes.sort_unstable();
        quotes.dedup();
        if quotes.len() > MAX_QUOTES_PER_CLAIM {
            return Err(ResearchError::invalid(format!(
                "a claim may link at most {MAX_QUOTES_PER_CLAIM} quotes"
            )));
        }
        if kind == ClaimKind::Fact && quotes.is_empty() {
            return Err(ResearchError::invalid(
                "a fact must link at least one quote (add_quote first); \
                 record it as an inference or uncertain claim otherwise",
            ));
        }
        let now = ts(Utc::now());
        let mut tx = self.begin().await?;
        for q in &quotes {
            let found: Option<i64> = sqlx::query_scalar(sql::SELECT_QUOTE_SOURCE)
                .bind(&scope.id)
                .bind(q)
                .fetch_optional(&mut *tx)
                .await?;
            if found.is_none() {
                return Err(ResearchError::not_found("quote", Kind::Quote.label(*q)));
            }
        }
        if let Some(qs) = question_seq {
            let found = sqlx::query(sql::SELECT_QUESTION)
                .bind(&scope.id)
                .bind(qs)
                .fetch_optional(&mut *tx)
                .await?;
            if found.is_none() {
                return Err(ResearchError::not_found(
                    "question",
                    Kind::Question.label(qs),
                ));
            }
        }
        Self::touch(&mut tx, scope, &now).await?;
        let seq = Self::next_seq(&mut tx, sql::NEXT_CLAIM, scope, MAX_CLAIMS, "claims").await?;
        sqlx::query(sql::INSERT_CLAIM)
            .bind(&scope.id)
            .bind(seq)
            .bind(&text)
            .bind(kind.as_str())
            .bind(question_seq)
            .bind(&now)
            .execute(&mut *tx)
            .await?;
        for q in &quotes {
            sqlx::query(sql::INSERT_CLAIM_QUOTE)
                .bind(&scope.id)
                .bind(seq)
                .bind(q)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(Claim {
            seq,
            text,
            kind,
            question_seq,
            quote_seqs: quotes,
        })
    }

    /// Everything in a notebook; empty if nothing was recorded yet.
    pub async fn load(&self, scope: &NotebookScope) -> Result<Notebook, ResearchError> {
        rows::load(&self.pool, &scope.id).await
    }
}
