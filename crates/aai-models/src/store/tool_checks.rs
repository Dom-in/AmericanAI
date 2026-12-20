//! The latest tool check per account and model (`model_tool_checks`,
//! migration 0112): what one request a person asked for showed, for models
//! whose provider does not report tool use.

use super::CatalogStore;
use crate::codec::model_id as clean_model_id;
use crate::error::Result;
use aai_core::id::AccountId;
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::Row;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCheck {
    pub account_id: AccountId,
    pub model_id: String,
    pub checked_at: DateTime<Utc>,
    /// The model called the tool correctly.
    pub passed: bool,
    /// What was seen, in plain words; may quote the model.
    pub detail: String,
}

impl CatalogStore {
    /// Store the result, replacing an earlier one of the same model.
    pub async fn record_tool_check(
        &self,
        account_id: AccountId,
        model_id: &str,
        passed: bool,
        detail: &str,
    ) -> Result<ToolCheck> {
        let check = ToolCheck {
            account_id,
            model_id: clean_model_id(model_id)?,
            // As stored, so what is returned equals what is read back later.
            checked_at: parse_ts(&ts(aai_core::now()))?,
            passed,
            detail: detail.to_string(),
        };
        sqlx::query(
            "INSERT INTO model_tool_checks (account_id, model_id, checked_at, passed, detail)
             VALUES (?, ?, ?, ?, ?)
             ON CONFLICT (account_id, model_id) DO UPDATE SET
                checked_at = excluded.checked_at, passed = excluded.passed, detail = excluded.detail",
        )
        .bind(account_id.to_string())
        .bind(&check.model_id)
        .bind(ts(check.checked_at))
        .bind(passed)
        .bind(detail)
        .execute(&self.pool)
        .await?;
        Ok(check)
    }

    /// Every model's latest check.
    pub async fn tool_checks(&self) -> Result<Vec<ToolCheck>> {
        sqlx::query(
            "SELECT account_id, model_id, checked_at, passed, detail FROM model_tool_checks",
        )
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(|r| {
            let account: String = r.try_get("account_id")?;
            Ok(ToolCheck {
                account_id: account
                    .parse()
                    .map_err(|_| StorageError::Corrupt(format!("account id {account:?}")))?,
                model_id: r.try_get("model_id")?,
                checked_at: parse_ts(r.try_get("checked_at")?)?,
                passed: r.try_get("passed")?,
                detail: r.try_get("detail")?,
            })
        })
        .collect()
    }
}
