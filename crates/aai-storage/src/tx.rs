//! Write transactions.
//!
//! sqlx's `pool.begin()` issues a plain (DEFERRED) `BEGIN`. On a WAL file
//! database, a DEFERRED transaction that reads first takes a read snapshot;
//! if another connection commits before it writes, its first write fails at
//! once with `SQLITE_BUSY_SNAPSHOT` (extended code 517, "database is
//! locked"), or with plain `SQLITE_BUSY` when two such readers both try to
//! upgrade. `busy_timeout` cannot help: waiting would not make the stale
//! snapshot current. `BEGIN IMMEDIATE` takes the write lock up front, so
//! concurrent writers queue on `busy_timeout` instead of failing.
//!
//! Every transaction that writes uses [`begin_write`]. Read-only transactions
//! may keep `pool.begin()`.

use sqlx::{Sqlite, SqlitePool, Transaction};

/// Open a write transaction with `BEGIN IMMEDIATE`.
///
/// Inside the transaction, run every query on the returned transaction, never
/// on the pool: the pool may have only one connection (the in-memory test
/// database), and a second connection would not see uncommitted rows.
pub async fn begin_write(pool: &SqlitePool) -> Result<Transaction<'static, Sqlite>, sqlx::Error> {
    pool.begin_with("BEGIN IMMEDIATE").await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Db;

    const KEY: &str = "tx-regression-counter";
    const ROUNDS: i64 = 40;

    /// Read the counter, yield so the other writer can interleave, then write
    /// it back incremented: the read-then-write shape that fails at once
    /// ("database is locked", code 5 or 517) under DEFERRED.
    async fn bump(pool: &SqlitePool) -> Result<(), sqlx::Error> {
        let mut tx = begin_write(pool).await?;
        let row: Option<(String,)> = sqlx::query_as("SELECT value FROM settings WHERE key = ?")
            .bind(KEY)
            .fetch_optional(&mut *tx)
            .await?;
        let n: i64 = row.map_or(0, |(v,)| v.parse().expect("counter is an integer"));
        tokio::task::yield_now().await;
        sqlx::query(
            "INSERT INTO settings (key, value, updated_at) VALUES (?, ?, 'now')
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        )
        .bind(KEY)
        .bind((n + 1).to_string())
        .execute(&mut *tx)
        .await?;
        tx.commit().await
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_read_then_write_on_wal_file_db_never_hits_busy_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("tx.db")).await.unwrap();
        let (mode,): (String,) = sqlx::query_as("PRAGMA journal_mode")
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert_eq!(mode.to_ascii_lowercase(), "wal");

        let writers: Vec<_> = (0..2)
            .map(|_| {
                let pool = db.pool().clone();
                tokio::spawn(async move {
                    for _ in 0..ROUNDS {
                        bump(&pool).await?;
                    }
                    Ok::<(), sqlx::Error>(())
                })
            })
            .collect();
        for w in writers {
            w.await
                .unwrap()
                .expect("no writer may fail (e.g. with 517)");
        }

        let (v,): (String,) = sqlx::query_as("SELECT value FROM settings WHERE key = ?")
            .bind(KEY)
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert_eq!(
            v.parse::<i64>().unwrap(),
            2 * ROUNDS,
            "no update may be lost"
        );
        db.close().await;
    }
}
