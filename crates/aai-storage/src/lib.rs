//! AmericanAI persistence layer.
//!
//! Owns the SQLite connection pool and schema migrations, plus the two
//! cross-cutting stores every subsystem uses: the durable event log and
//! key/value settings. Domain crates (organisation, tasks, gateway) implement
//! their own repositories on top of [`Db`], keeping SQL next to the types it maps.

mod events;
pub mod maintenance;
mod settings;
mod tx;

pub use events::EventLog;
pub use settings::Settings;
pub use tx::begin_write;

use aai_core::CoreError;
use sqlx::sqlite::{
    SqliteConnectOptions, SqliteConnection, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous,
};
use sqlx::{ConnectOptions, SqlitePool};
use std::path::Path;
use std::str::FromStr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub use sqlx;

static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// `PRAGMA cache_size` for file databases: -32000 means 32 000 KiB per connection.
const CACHE_SIZE_KIB: i64 = -32_000;

#[derive(Clone)]
pub struct Db {
    pool: SqlitePool,
    /// In-memory only: a connection outside the pool that keeps the database
    /// alive. Never used for queries.
    _keep_alive: Option<Arc<Mutex<SqliteConnection>>>,
}

impl Db {
    /// Open (creating if needed) the database file and apply pending migrations.
    pub async fn open(path: &Path) -> Result<Self, StorageError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| StorageError::Io(e.to_string()))?;
        }
        let opts = SqliteConnectOptions::from_str(&format!("sqlite://{}", path.display()))?
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .foreign_keys(true)
            .busy_timeout(Duration::from_secs(5))
            // Page cache per connection, in KiB (negative = size, not pages).
            // SQLite's default is 2 MiB, smaller than the hot indexes of a
            // busy workforce (tasks, history, events, notifications run to
            // tens of MiB), so every worker pass and dashboard re-read the
            // same pages from the OS. 32 MiB holds them. The cache only
            // grows as pages are read, so a small database costs no more,
            // and the ceiling (8 connections x 32 MiB) stays well within a
            // desktop's memory.
            .pragma("cache_size", CACHE_SIZE_KIB.to_string());
        let pool = SqlitePoolOptions::new()
            .max_connections(8)
            .connect_with(opts)
            .await?;
        Self::migrate(pool).await
    }

    /// A private in-memory database, for tests.
    ///
    /// sqlx names every `:memory:` database and opens it in shared-cache
    /// mode, so it lives exactly as long as one connection to it is open.
    /// The pool's connection is not enough: sqlx closes it when a caller
    /// gives up on a query while the pool is handing it out (a `select!`, a
    /// timeout, an aborted task), and the next query then opened a new,
    /// empty database ("no such table"). A second connection held here, out
    /// of the pool's reach, keeps the database for as long as the `Db` lives.
    pub async fn open_in_memory() -> Result<Self, StorageError> {
        let opts = SqliteConnectOptions::from_str("sqlite::memory:")?.foreign_keys(true);
        let keep_alive = opts.connect().await?;
        let pool = SqlitePoolOptions::new()
            // One connection serialises writers the way a file database's
            // locks would; the keep-alive connection never takes a lock.
            .max_connections(1)
            .idle_timeout(None)
            .max_lifetime(None)
            // An in-process SQLite connection cannot have hung up, and the
            // check is the very await where a cancelled caller made sqlx
            // drop the connection.
            .test_before_acquire(false)
            .connect_with(opts)
            .await?;
        let mut db = Self::migrate(pool).await?;
        db._keep_alive = Some(Arc::new(Mutex::new(keep_alive)));
        Ok(db)
    }

    async fn migrate(pool: SqlitePool) -> Result<Self, StorageError> {
        MIGRATOR.run(&pool).await?;
        Ok(Self {
            pool,
            _keep_alive: None,
        })
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub fn events(&self) -> EventLog {
        EventLog::new(self.pool.clone())
    }

    pub fn settings(&self) -> Settings {
        Settings::new(self.pool.clone())
    }

    pub async fn close(&self) {
        self.pool.close().await;
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("database error: {0}")]
    Sqlx(#[from] sqlx::Error),
    #[error("migration error: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),
    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("io error: {0}")]
    Io(String),
    #[error("corrupt record: {0}")]
    Corrupt(String),
}

impl From<StorageError> for CoreError {
    fn from(e: StorageError) -> Self {
        CoreError::Storage(e.to_string())
    }
}

/// Parse an RFC3339 column. Corrupt timestamps are reported, not silently defaulted.
pub fn parse_ts(s: &str) -> Result<chrono::DateTime<chrono::Utc>, StorageError> {
    chrono::DateTime::parse_from_rfc3339(s)
        .map(|d| d.with_timezone(&chrono::Utc))
        .map_err(|e| StorageError::Corrupt(format!("timestamp {s:?}: {e}")))
}

pub fn ts(t: chrono::DateTime<chrono::Utc>) -> String {
    t.to_rfc3339_opts(chrono::SecondsFormat::Micros, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn migrations_apply_to_fresh_file_database() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("americanai.db");
        let db = Db::open(&path).await.unwrap();
        let (n,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM companies")
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert_eq!(n, 0);
        db.close().await;
        // Re-opening an already migrated database must be a no-op.
        let db = Db::open(&path).await.unwrap();
        db.close().await;
    }

    #[tokio::test]
    async fn file_connections_get_the_larger_page_cache() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("cache.db")).await.unwrap();
        let (size,): (i64,) = sqlx::query_as("PRAGMA cache_size")
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert_eq!(size, CACHE_SIZE_KIB);
        db.close().await;
    }

    #[tokio::test]
    async fn foreign_keys_are_enforced() {
        let db = Db::open_in_memory().await.unwrap();
        let r = sqlx::query("INSERT INTO departments (id, company_id, name, created_at) VALUES ('d', 'missing', 'x', 'now')")
            .execute(db.pool())
            .await;
        assert!(
            r.is_err(),
            "inserting a department for a missing company must fail"
        );
    }
}
