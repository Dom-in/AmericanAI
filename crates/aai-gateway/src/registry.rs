//! Live model registry: what each account has reported, plus user overrides.

use crate::types::{ModelInfo, ModelOverrides};
use aai_core::id::AccountId;
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RegisteredModel {
    pub account_id: AccountId,
    /// Provider-reported info with user overrides applied.
    pub info: ModelInfo,
    pub overrides: ModelOverrides,
    /// Present in the account's most recent listing.
    pub available: bool,
    pub discovered_at: DateTime<Utc>,
    pub last_verified_at: Option<DateTime<Utc>>,
}

#[derive(Clone)]
pub struct ModelRepo {
    pool: SqlitePool,
}

impl ModelRepo {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Replace an account's listing: upsert reported models and mark the rest unavailable.
    /// Overrides are preserved across re-discovery.
    pub async fn sync(&self, account: AccountId, models: &[ModelInfo]) -> Result<(), StorageError> {
        let now = ts(aai_core::now());
        let mut tx = aai_storage::begin_write(&self.pool).await?;
        sqlx::query("UPDATE models SET available = 0 WHERE account_id = ?")
            .bind(account.to_string())
            .execute(&mut *tx)
            .await?;
        for m in models {
            sqlx::query(
                "INSERT INTO models (account_id, model_id, display_name, info, available, discovered_at, last_verified_at)
                 VALUES (?, ?, ?, ?, 1, ?, ?)
                 ON CONFLICT(account_id, model_id) DO UPDATE SET
                   display_name = excluded.display_name, info = excluded.info, available = 1,
                   last_verified_at = excluded.last_verified_at",
            )
            .bind(account.to_string())
            .bind(&m.model_id)
            .bind(&m.display_name)
            .bind(serde_json::to_string(m)?)
            .bind(&now)
            .bind(&now)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Register a model the provider does not list (e.g. Perplexity). Marked available
    /// but unverified until a request succeeds.
    pub async fn add_manual(
        &self,
        account: AccountId,
        info: &ModelInfo,
    ) -> Result<(), StorageError> {
        sqlx::query(
            "INSERT INTO models (account_id, model_id, display_name, info, available, discovered_at)
             VALUES (?, ?, ?, ?, 1, ?) ON CONFLICT(account_id, model_id) DO UPDATE SET available = 1",
        )
        .bind(account.to_string())
        .bind(&info.model_id)
        .bind(&info.display_name)
        .bind(serde_json::to_string(info)?)
        .bind(ts(aai_core::now()))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn mark_verified(
        &self,
        account: AccountId,
        model_id: &str,
    ) -> Result<(), StorageError> {
        sqlx::query("UPDATE models SET last_verified_at = ? WHERE account_id = ? AND model_id = ?")
            .bind(ts(aai_core::now()))
            .bind(account.to_string())
            .bind(model_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn set_overrides(
        &self,
        account: AccountId,
        model_id: &str,
        o: &ModelOverrides,
    ) -> Result<bool, StorageError> {
        let r =
            sqlx::query("UPDATE models SET overrides = ? WHERE account_id = ? AND model_id = ?")
                .bind(serde_json::to_string(o)?)
                .bind(account.to_string())
                .bind(model_id)
                .execute(&self.pool)
                .await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn list(
        &self,
        account: Option<AccountId>,
    ) -> Result<Vec<RegisteredModel>, StorageError> {
        let sql = "SELECT account_id, info, overrides, available, discovered_at, last_verified_at FROM models
                   WHERE (?1 IS NULL OR account_id = ?1) ORDER BY account_id, model_id";
        let rows = sqlx::query(sql)
            .bind(account.map(|a| a.to_string()))
            .fetch_all(&self.pool)
            .await?;
        rows.iter()
            .map(|r| {
                let acc: String = r.get("account_id");
                let info: ModelInfo = serde_json::from_str(r.get("info"))?;
                let overrides: ModelOverrides = serde_json::from_str(r.get("overrides"))?;
                Ok(RegisteredModel {
                    account_id: acc
                        .parse()
                        .map_err(|_| StorageError::Corrupt(format!("account id {acc}")))?,
                    info: info.with_overrides(&overrides),
                    overrides,
                    available: r.get("available"),
                    discovered_at: parse_ts(r.get("discovered_at"))?,
                    last_verified_at: r
                        .get::<Option<String>, _>("last_verified_at")
                        .map(|s| parse_ts(&s))
                        .transpose()?,
                })
            })
            .collect()
    }
}
