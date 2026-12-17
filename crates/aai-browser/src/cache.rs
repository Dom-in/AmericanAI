//! Response cache in SQLite, keyed by canonical URL.
//!
//! Stored bodies are public, unauthenticated responses (this crate never sends
//! credentials or cookies), so entries are shared between scopes. Policy is
//! evaluated before the cache is consulted, so a cached copy never bypasses a
//! domain rule or the SSRF checks.

use crate::BrowserResult;
use crate::provenance::RedirectHop;
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use sqlx::{Row, SqlitePool};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheEntry {
    pub cache_key: String,
    pub final_url: String,
    pub redirect_chain: Vec<RedirectHop>,
    pub status: u16,
    pub content_type: String,
    pub content_language: Option<String>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub body: Vec<u8>,
    pub content_hash: String,
    pub truncated: bool,
    pub fetched_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
}

impl CacheEntry {
    pub fn is_fresh(&self, now: DateTime<Utc>) -> bool {
        self.expires_at > now
    }

    pub fn has_validator(&self) -> bool {
        self.etag.is_some() || self.last_modified.is_some()
    }
}

#[derive(Clone)]
pub struct CacheRepo {
    pool: SqlitePool,
}

impl CacheRepo {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn get(&self, cache_key: &str) -> BrowserResult<Option<CacheEntry>> {
        let row = sqlx::query(
            "SELECT cache_key, final_url, redirect_chain, status, content_type, content_language, etag, last_modified,
                    body, content_hash, truncated, fetched_at, expires_at
             FROM browser_cache WHERE cache_key=?",
        )
        .bind(cache_key)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| from_row(&r)).transpose()?)
    }

    pub async fn put(&self, e: &CacheEntry) -> BrowserResult<()> {
        sqlx::query(
            "INSERT INTO browser_cache (cache_key, final_url, redirect_chain, status, content_type, content_language, etag,
                                        last_modified, body, content_hash, truncated, fetched_at, expires_at)
             VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)
             ON CONFLICT (cache_key) DO UPDATE SET
                final_url=excluded.final_url, redirect_chain=excluded.redirect_chain, status=excluded.status,
                content_type=excluded.content_type, content_language=excluded.content_language, etag=excluded.etag,
                last_modified=excluded.last_modified, body=excluded.body, content_hash=excluded.content_hash,
                truncated=excluded.truncated, fetched_at=excluded.fetched_at, expires_at=excluded.expires_at",
        )
        .bind(&e.cache_key)
        .bind(&e.final_url)
        .bind(serde_json::to_string(&e.redirect_chain)?)
        .bind(i64::from(e.status))
        .bind(&e.content_type)
        .bind(&e.content_language)
        .bind(&e.etag)
        .bind(&e.last_modified)
        .bind(&e.body)
        .bind(&e.content_hash)
        .bind(e.truncated)
        .bind(ts(e.fetched_at))
        .bind(ts(e.expires_at))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Extend an entry's life after the origin confirmed it is unchanged.
    pub async fn refresh(&self, cache_key: &str, expires_at: DateTime<Utc>) -> BrowserResult<()> {
        sqlx::query("UPDATE browser_cache SET expires_at=? WHERE cache_key=?")
            .bind(ts(expires_at))
            .bind(cache_key)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn remove(&self, cache_key: &str) -> BrowserResult<bool> {
        let r = sqlx::query("DELETE FROM browser_cache WHERE cache_key=?")
            .bind(cache_key)
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Delete entries whose TTL passed before `cutoff`. Returns how many were removed.
    pub async fn purge_expired_before(&self, cutoff: DateTime<Utc>) -> BrowserResult<u64> {
        let r = sqlx::query("DELETE FROM browser_cache WHERE expires_at < ?")
            .bind(ts(cutoff))
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected())
    }

    pub async fn clear(&self) -> BrowserResult<u64> {
        let r = sqlx::query("DELETE FROM browser_cache")
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected())
    }
}

fn from_row(r: &sqlx::sqlite::SqliteRow) -> Result<CacheEntry, StorageError> {
    let status: i64 = r.get("status");
    Ok(CacheEntry {
        cache_key: r.get("cache_key"),
        final_url: r.get("final_url"),
        redirect_chain: serde_json::from_str(r.get("redirect_chain"))?,
        status: u16::try_from(status)
            .map_err(|_| StorageError::Corrupt(format!("cache status {status}")))?,
        content_type: r.get("content_type"),
        content_language: r.get("content_language"),
        etag: r.get("etag"),
        last_modified: r.get("last_modified"),
        body: r.get("body"),
        content_hash: r.get("content_hash"),
        truncated: r.get("truncated"),
        fetched_at: parse_ts(r.get("fetched_at"))?,
        expires_at: parse_ts(r.get("expires_at"))?,
    })
}
