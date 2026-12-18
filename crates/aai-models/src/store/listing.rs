//! The outcome of listing attempts, per scope: a failed listing is recorded
//! here and changes nothing else.

use super::CatalogStore;
use crate::codec::{self, enum_str, parse_enum};
use crate::error::{CatalogError, Result};
use crate::types::{PROVIDER_WIDE, Scope};
use aai_core::id::AccountId;
use aai_gateway::ProviderKind;
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use sqlx::sqlite::SqliteRow;

/// The outcome of the last listing attempt for a scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListingStatus {
    pub last_attempt_at: DateTime<Utc>,
    pub last_success_at: Option<DateTime<Utc>>,
    pub last_failure_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    /// Failures since the last success; 0 when the latest attempt succeeded.
    pub consecutive_failures: u32,
    /// Models in the last successful listing.
    pub last_count: Option<u32>,
}

impl ListingStatus {
    /// The latest attempt failed (the catalogue still shows the last good listing).
    pub fn is_failing(&self) -> bool {
        self.consecutive_failures > 0
    }
}

/// A listing status with the scope it belongs to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScopeListingStatus {
    pub scope: Scope,
    pub status: ListingStatus,
}

const COLS: &str = "provider, account_id, last_attempt_at, last_success_at, last_failure_at, last_error, consecutive_failures, last_count";

/// Bound on [`CatalogStore::listing_statuses`]: one row per account, so far above any real setup.
pub const MAX_LISTING_ROWS: i64 = 10_000;

const LISTING_FAILED: &str =
    "INSERT INTO model_catalog_listings (provider, scope_key, account_id, last_attempt_at,
       last_failure_at, last_error, consecutive_failures) VALUES (?, ?, ?, ?, ?, ?, 1)
     ON CONFLICT(provider, scope_key) DO UPDATE SET last_attempt_at = excluded.last_attempt_at,
       last_failure_at = excluded.last_failure_at, last_error = excluded.last_error,
       consecutive_failures = model_catalog_listings.consecutive_failures + 1";

fn opt_ts(r: &SqliteRow, c: &str) -> Result<Option<DateTime<Utc>>> {
    Ok(r.try_get::<Option<String>, _>(c)?
        .map(|s| parse_ts(&s))
        .transpose()?)
}

fn count(n: i64) -> u32 {
    n.clamp(0, i64::from(u32::MAX)) as u32
}

fn status_from(r: &SqliteRow) -> Result<ListingStatus> {
    Ok(ListingStatus {
        last_attempt_at: parse_ts(r.try_get("last_attempt_at")?)?,
        last_success_at: opt_ts(r, "last_success_at")?,
        last_failure_at: opt_ts(r, "last_failure_at")?,
        last_error: r.try_get("last_error")?,
        consecutive_failures: count(r.try_get("consecutive_failures")?),
        last_count: r.try_get::<Option<i64>, _>("last_count")?.map(count),
    })
}

fn scope_from(r: &SqliteRow) -> Result<Scope> {
    let provider: ProviderKind = parse_enum("provider", r.try_get("provider")?)?;
    Ok(match r.try_get::<Option<String>, _>("account_id")? {
        None => Scope::provider_wide(provider),
        Some(s) => Scope::account(
            s.parse::<AccountId>().map_err(|_| {
                CatalogError::Storage(StorageError::Corrupt(format!("account id {s:?}")))
            })?,
            provider,
        ),
    })
}

impl CatalogStore {
    /// Record a failed listing. No model is marked unavailable.
    pub async fn record_listing_failure(&self, scope: Scope, error: &str) -> Result<()> {
        let now = ts(self.now());
        let error = match codec::clip(error.trim(), codec::MAX_TEXT) {
            e if e.is_empty() => "listing failed (no message)".to_string(),
            e => e,
        };
        sqlx::query(LISTING_FAILED)
            .bind(enum_str(&scope.provider())?)
            .bind(scope.key())
            .bind(scope.account_id().map(|a| a.to_string()))
            .bind(&now)
            .bind(&now)
            .bind(error)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// The listing status of one scope; `None` if it was never listed.
    pub async fn listing_status(&self, scope: Scope) -> Result<Option<ListingStatus>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM model_catalog_listings WHERE provider = ? AND scope_key = ?"
        )))
        .bind(enum_str(&scope.provider())?)
        .bind(scope.key())
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(status_from).transpose()
    }

    /// Every scope's listing status (last successful sync time, and the
    /// failure if the latest attempt failed), for the provider screen.
    /// Failing scopes first, then by provider. Use
    /// [`ListingStatus::is_failing`] to pick out failed listings.
    pub async fn listing_statuses(&self) -> Result<Vec<ScopeListingStatus>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM model_catalog_listings
             ORDER BY consecutive_failures = 0, provider, scope_key = '{PROVIDER_WIDE}' DESC, scope_key LIMIT ?"
        )))
        .bind(MAX_LISTING_ROWS + 1)
        .fetch_all(&self.pool)
        .await?;
        if rows.len() as i64 > MAX_LISTING_ROWS {
            return Err(CatalogError::Invalid(format!(
                "more than {MAX_LISTING_ROWS} listing records"
            )));
        }
        rows.iter()
            .map(|r| {
                Ok(ScopeListingStatus {
                    scope: scope_from(r)?,
                    status: status_from(r)?,
                })
            })
            .collect()
    }
}
