//! The catalogue store: SQLite rows in `model_catalog`, `model_capabilities`
//! and `model_catalog_listings` (migration 0041).
//!
//! Every read-then-write runs in one `BEGIN IMMEDIATE` transaction, and no
//! other pool query is made while it is open (the in-memory test database has
//! a single connection).

mod listing;
mod manual;
mod price;
mod probes;
mod row;
mod settings;
mod sync;
mod tool_checks;

pub use listing::{ListingStatus, MAX_LISTING_ROWS, ScopeListingStatus};
pub use manual::{ManualModel, ManualPatch};
pub use probes::{KEEP_PER_MODEL, ProbeReport};
pub use settings::{PriceInput, SettingsPatch, TierInput};
pub use sync::{SkippedModel, SyncOutcome, SyncReport};
pub use tool_checks::ToolCheck;

use crate::codec::enum_str;
use crate::error::{CatalogError, Result};
use crate::family::FamilyTable;
use crate::types::{Capability, CapabilitySet, CatalogEntry, ModelKey};
use chrono::{DateTime, Utc};
use sqlx::{Sqlite, SqliteConnection, SqlitePool};
use std::sync::Arc;

pub(crate) use row::{ENTRY_COLS, entry_from_row};

/// Source of "now"; injectable so first-seen and unavailable-since are testable.
pub type Clock = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;

#[derive(Clone)]
pub struct CatalogStore {
    pub(crate) pool: SqlitePool,
    pub(crate) families: Arc<FamilyTable>,
    clock: Clock,
}

impl CatalogStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            families: Arc::new(FamilyTable::default()),
            clock: Arc::new(aai_core::now),
        }
    }

    pub fn with_families(mut self, families: FamilyTable) -> Self {
        self.families = Arc::new(families);
        self
    }

    pub fn with_clock(mut self, clock: Clock) -> Self {
        self.clock = clock;
        self
    }

    pub(crate) fn now(&self) -> DateTime<Utc> {
        (self.clock)()
    }

    pub fn families(&self) -> &FamilyTable {
        &self.families
    }

    /// One entry, or `None` when the scope has no such model.
    pub async fn get(&self, key: &ModelKey) -> Result<Option<CatalogEntry>> {
        let mut conn = self.pool.acquire().await?;
        fetch_entry(&mut conn, key).await
    }

    /// Like [`Self::get`], but a missing model is an error.
    pub async fn require(&self, key: &ModelKey) -> Result<CatalogEntry> {
        self.get(key).await?.ok_or_else(|| CatalogError::NotFound {
            model_id: key.model_id.clone(),
        })
    }

    pub(crate) async fn begin_immediate(&self) -> Result<sqlx::Transaction<'static, Sqlite>> {
        Ok(self.pool.begin_with("BEGIN IMMEDIATE").await?)
    }
}

pub(crate) async fn fetch_entry(
    conn: &mut SqliteConnection,
    key: &ModelKey,
) -> Result<Option<CatalogEntry>> {
    let sql = format!(
        "SELECT {ENTRY_COLS} FROM model_catalog m WHERE m.provider = ? AND m.scope_key = ? AND m.model_id = ?"
    );
    let row = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(enum_str(&key.scope.provider())?)
        .bind(key.scope.key())
        .bind(&key.model_id)
        .fetch_optional(&mut *conn)
        .await?;
    row.as_ref().map(entry_from_row).transpose()
}

/// The row id of a key, inside a transaction.
pub(crate) async fn row_id(conn: &mut SqliteConnection, key: &ModelKey) -> Result<i64> {
    let id: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM model_catalog WHERE provider = ? AND scope_key = ? AND model_id = ?",
    )
    .bind(enum_str(&key.scope.provider())?)
    .bind(key.scope.key())
    .bind(&key.model_id)
    .fetch_optional(&mut *conn)
    .await?;
    id.ok_or_else(|| CatalogError::NotFound {
        model_id: key.model_id.clone(),
    })
}

/// Write capability values. With `keep_manual`, values the owner set stay.
pub(crate) async fn write_capabilities(
    conn: &mut SqliteConnection,
    catalog_id: i64,
    caps: &CapabilitySet,
    keep_manual: bool,
) -> Result<()> {
    let sql = if keep_manual {
        "INSERT INTO model_capabilities (catalog_id, capability, support, source) VALUES (?, ?, ?, ?)
         ON CONFLICT(catalog_id, capability) DO UPDATE SET support = excluded.support, source = excluded.source
         WHERE model_capabilities.source <> 'manual'"
    } else {
        "INSERT INTO model_capabilities (catalog_id, capability, support, source) VALUES (?, ?, ?, ?)
         ON CONFLICT(catalog_id, capability) DO UPDATE SET support = excluded.support, source = excluded.source"
    };
    for c in Capability::ALL {
        let v = caps.get(c);
        sqlx::query(sql)
            .bind(catalog_id)
            .bind(enum_str(&c)?)
            .bind(enum_str(&v.support)?)
            .bind(enum_str(&v.source)?)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}
