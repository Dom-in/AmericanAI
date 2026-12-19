//! Row mapping and whole-notebook loading. Bad stored values are reported as
//! corrupt records, never defaulted.

use super::sql;
use crate::error::ResearchError;
use crate::model::*;
use aai_storage::{StorageError, parse_ts};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};

fn corrupt<T>(what: &str, r: Result<T, ResearchError>) -> Result<T, ResearchError> {
    r.map_err(|e| ResearchError::Storage(StorageError::Corrupt(format!("{what}: {e}"))))
}

pub(super) fn question(row: &SqliteRow) -> Result<Question, ResearchError> {
    let status: String = row.try_get("status")?;
    Ok(Question {
        seq: row.try_get("seq")?,
        text: row.try_get("text")?,
        status: corrupt("question status", QuestionStatus::parse(&status))?,
        resolution: row.try_get("resolution")?,
    })
}

pub(super) fn source(row: &SqliteRow) -> Result<Source, ResearchError> {
    let source_type: String = row.try_get("source_type")?;
    let status: String = row.try_get("status")?;
    let accessed: String = row.try_get("accessed_at")?;
    Ok(Source {
        seq: row.try_get("seq")?,
        url: row.try_get("url")?,
        normalized_url: row.try_get("normalized_url")?,
        title: row.try_get("title")?,
        publisher: row.try_get("publisher")?,
        source_type: corrupt("source type", SourceType::parse(&source_type))?,
        reliability_note: row.try_get("reliability_note")?,
        published_at: row.try_get("published_at")?,
        accessed_at: parse_ts(&accessed)?,
        content_hash: row.try_get("content_hash")?,
        status: corrupt("source status", SourceStatus::parse(&status))?,
        duplicate_of: row.try_get("duplicate_of")?,
    })
}

fn quote(row: &SqliteRow) -> Result<Quote, ResearchError> {
    Ok(Quote {
        seq: row.try_get("seq")?,
        source_seq: row.try_get("source_seq")?,
        excerpt: row.try_get("excerpt")?,
        location: row.try_get("location")?,
    })
}

fn claim(row: &SqliteRow) -> Result<Claim, ResearchError> {
    let kind: String = row.try_get("kind")?;
    Ok(Claim {
        seq: row.try_get("seq")?,
        text: row.try_get("text")?,
        kind: corrupt("claim kind", ClaimKind::parse(&kind))?,
        question_seq: row.try_get("question_seq")?,
        quote_seqs: Vec::new(),
    })
}

/// Read a whole notebook in one read transaction (a consistent snapshot).
/// Its size is bounded by the per-notebook caps.
pub(super) async fn load(pool: &SqlitePool, id: &str) -> Result<Notebook, ResearchError> {
    let mut conn = pool.begin().await?;
    let questions = sqlx::query(sql::SELECT_QUESTIONS)
        .bind(id)
        .fetch_all(&mut *conn)
        .await?
        .iter()
        .map(question)
        .collect::<Result<Vec<_>, _>>()?;
    let sources = sqlx::query(sql::SELECT_SOURCES)
        .bind(id)
        .fetch_all(&mut *conn)
        .await?
        .iter()
        .map(source)
        .collect::<Result<Vec<_>, _>>()?;
    let quotes = sqlx::query(sql::SELECT_QUOTES)
        .bind(id)
        .fetch_all(&mut *conn)
        .await?
        .iter()
        .map(quote)
        .collect::<Result<Vec<_>, _>>()?;
    let mut claims = sqlx::query(sql::SELECT_CLAIMS)
        .bind(id)
        .fetch_all(&mut *conn)
        .await?
        .iter()
        .map(claim)
        .collect::<Result<Vec<_>, _>>()?;
    let links: Vec<(i64, i64)> = sqlx::query_as(sql::SELECT_CLAIM_QUOTES)
        .bind(id)
        .fetch_all(&mut *conn)
        .await?;
    for (claim_seq, quote_seq) in links {
        let Some(c) = claims.iter_mut().find(|c| c.seq == claim_seq) else {
            return Err(ResearchError::Storage(StorageError::Corrupt(format!(
                "claim link to missing claim C{claim_seq}"
            ))));
        };
        c.quote_seqs.push(quote_seq);
    }
    conn.commit().await?;
    Ok(Notebook {
        questions,
        sources,
        quotes,
        claims,
    })
}
