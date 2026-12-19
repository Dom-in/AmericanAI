//! What the owner has looked at in the review inbox (`review_seen`, migration
//! 0067): per signed-in user and item, the fingerprint of the item as it was
//! shown. An item whose fingerprint has moved on since is "changed since
//! seen" and has to be looked at again.

use aai_core::CoreResult;
use aai_storage::sqlx::{self, Row, SqlitePool};
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Duration, Utc};
use std::collections::HashMap;

/// Rows older than this are pruned when a new one is written; items rarely
/// wait that long, and an expired row only makes an item "unseen" again.
const KEEP_FOR_DAYS: i64 = 90;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenRow {
    pub fingerprint: String,
    pub seen_at: DateTime<Utc>,
}

#[derive(Clone)]
pub struct SeenStore {
    pool: SqlitePool,
}

impl SeenStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Every item `user` has marked seen, by item key.
    pub async fn for_user(&self, user: &str) -> CoreResult<HashMap<String, SeenRow>> {
        let rows = sqlx::query(
            "SELECT item_key, fingerprint, seen_at FROM review_seen WHERE user_id = ? LIMIT 5000",
        )
        .bind(user)
        .fetch_all(&self.pool)
        .await
        .map_err(StorageError::from)?;
        let mut out = HashMap::with_capacity(rows.len());
        for row in rows {
            let key: String = row.try_get("item_key").map_err(StorageError::from)?;
            let fingerprint: String = row.try_get("fingerprint").map_err(StorageError::from)?;
            let at: String = row.try_get("seen_at").map_err(StorageError::from)?;
            out.insert(
                key,
                SeenRow {
                    fingerprint,
                    seen_at: parse_ts(&at)?,
                },
            );
        }
        Ok(out)
    }

    /// Record that `user` saw `item_key` as `fingerprint` at `now`.
    pub async fn mark(
        &self,
        user: &str,
        item_key: &str,
        fingerprint: &str,
        now: DateTime<Utc>,
    ) -> CoreResult<()> {
        sqlx::query(
            "INSERT INTO review_seen (user_id, item_key, fingerprint, seen_at) VALUES (?, ?, ?, ?) \
             ON CONFLICT (user_id, item_key) DO UPDATE SET fingerprint = excluded.fingerprint, seen_at = excluded.seen_at",
        )
        .bind(user)
        .bind(item_key)
        .bind(fingerprint)
        .bind(ts(now))
        .execute(&self.pool)
        .await
        .map_err(StorageError::from)?;
        sqlx::query("DELETE FROM review_seen WHERE seen_at < ?")
            .bind(ts(now - Duration::days(KEEP_FOR_DAYS)))
            .execute(&self.pool)
            .await
            .map_err(StorageError::from)?;
        Ok(())
    }

    /// Forget an item once it has been decided.
    pub async fn forget(&self, item_key: &str) -> CoreResult<()> {
        sqlx::query("DELETE FROM review_seen WHERE item_key = ?")
            .bind(item_key)
            .execute(&self.pool)
            .await
            .map_err(StorageError::from)?;
        Ok(())
    }
}
