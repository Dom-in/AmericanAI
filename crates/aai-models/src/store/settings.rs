//! Owner settings, prices and access tiers entered by the owner.

use super::sync::{SET_PRICE, SET_TIER};
use super::{CatalogStore, fetch_entry, row_id};
use crate::codec::{self, enum_str};
use crate::error::{CatalogError, Result};
use crate::types::{AccessTier, CatalogEntry, ModelKey, Source};
use aai_core::id::CompanyId;
use aai_storage::ts;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// A change to the owner's settings. `None` (JSON: field absent) leaves a
/// field as it is; for the double options, JSON `null` (`Some(None)`) clears it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SettingsPatch {
    pub enabled: Option<bool>,
    pub favourite: Option<bool>,
    /// `Some(None)` removes the cap.
    #[serde(
        default,
        deserialize_with = "crate::types::tristate",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_tokens_per_request: Option<Option<u32>>,
    /// `Some(None)`: every company may use the model.
    #[serde(
        default,
        deserialize_with = "crate::types::tristate",
        skip_serializing_if = "Option::is_none"
    )]
    pub allowed_companies: Option<Option<Vec<CompanyId>>>,
    pub priority: Option<i64>,
}

/// A price the owner read from the provider's price page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PriceInput {
    pub input_per_mtok: f64,
    pub output_per_mtok: f64,
    pub cached_input_per_mtok: Option<f64>,
    pub currency: String,
    pub source_url: Option<String>,
    /// When the price was read; defaults to now.
    pub as_of: Option<DateTime<Utc>>,
}

/// An access tier the owner read from the provider.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TierInput {
    pub tier: AccessTier,
    pub limit_text: Option<String>,
    pub source_url: Option<String>,
    pub as_of: Option<DateTime<Utc>>,
}

pub const PRIORITY_RANGE: std::ops::RangeInclusive<i64> = -1_000_000..=1_000_000;

impl CatalogStore {
    pub async fn update_settings(
        &self,
        key: &ModelKey,
        patch: &SettingsPatch,
    ) -> Result<CatalogEntry> {
        if patch.max_tokens_per_request == Some(Some(0)) {
            return Err(CatalogError::Invalid(
                "max tokens per request must be positive".into(),
            ));
        }
        if let Some(p) = patch.priority
            && !PRIORITY_RANGE.contains(&p)
        {
            return Err(CatalogError::Invalid(format!(
                "priority must be within {PRIORITY_RANGE:?}"
            )));
        }
        let allowed = match &patch.allowed_companies {
            None => None,
            Some(None) => Some(None),
            Some(Some(list)) => {
                let mut list = list.clone();
                list.sort();
                list.dedup();
                if list.is_empty() {
                    return Err(CatalogError::Invalid(
                        "the allowed company list is empty; disable the model instead".into(),
                    ));
                }
                Some(Some(serde_json::to_string(&list)?))
            }
        };
        let mut tx = self.begin_immediate().await?;
        let id = row_id(&mut tx, key).await?;
        sqlx::query(
            "UPDATE model_catalog SET
               enabled = COALESCE(?, enabled),
               favourite = COALESCE(?, favourite),
               max_tokens_per_request = CASE WHEN ? THEN ? ELSE max_tokens_per_request END,
               allowed_companies = CASE WHEN ? THEN ? ELSE allowed_companies END,
               priority = COALESCE(?, priority),
               updated_at = ?
             WHERE id = ?",
        )
        .bind(patch.enabled)
        .bind(patch.favourite)
        .bind(patch.max_tokens_per_request.is_some())
        .bind(patch.max_tokens_per_request.flatten().map(i64::from))
        .bind(allowed.is_some())
        .bind(allowed.flatten())
        .bind(patch.priority)
        .bind(ts(self.now()))
        .bind(id)
        .execute(&mut *tx)
        .await?;
        finish(tx, key).await
    }

    /// Set (or with `None`, clear) the owner's price. A cleared price is
    /// refilled by the next listing if the provider reports one.
    pub async fn set_price(
        &self,
        key: &ModelKey,
        price: Option<&PriceInput>,
    ) -> Result<CatalogEntry> {
        let now = self.now();
        let checked = match price {
            None => None,
            Some(p) => Some((
                codec::price("input price", p.input_per_mtok)?,
                codec::price("output price", p.output_per_mtok)?,
                p.cached_input_per_mtok
                    .map(|c| codec::price("cached input price", c))
                    .transpose()?,
                codec::currency(&p.currency)?,
                codec::opt_url("price source URL", p.source_url.as_deref())?,
                p.as_of.unwrap_or(now),
            )),
        };
        let mut tx = self.begin_immediate().await?;
        let id = row_id(&mut tx, key).await?;
        let q = sqlx::query(SET_PRICE);
        let q = match checked {
            Some((i, o, c, cur, url, as_of)) => q
                .bind(Some(i))
                .bind(Some(o))
                .bind(c)
                .bind(Some(cur))
                .bind(Some(enum_str(&Source::Manual)?))
                .bind(url)
                .bind(Some(ts(as_of))),
            None => q
                .bind(None::<f64>)
                .bind(None::<f64>)
                .bind(None::<f64>)
                .bind(None::<String>)
                .bind(None::<String>)
                .bind(None::<String>)
                .bind(None::<String>),
        };
        q.bind(ts(now)).bind(id).execute(&mut *tx).await?;
        finish(tx, key).await
    }

    /// Record the access tier. Free and promotional tiers need the provider's
    /// statement (a source URL); limited tiers need the limit in words. The
    /// local tier belongs to local providers only. `Unknown` clears the tier.
    pub async fn set_access_tier(&self, key: &ModelKey, t: &TierInput) -> Result<CatalogEntry> {
        let limit = codec::opt_text("limit text", t.limit_text.as_deref())?;
        let url = codec::opt_url("tier source URL", t.source_url.as_deref())?;
        if t.tier == AccessTier::Local && !key.scope.is_local() {
            return Err(CatalogError::Invalid(
                "only a provider running on this computer can have the local tier".into(),
            ));
        }
        if t.tier.is_free_claim() && url.is_none() {
            return Err(CatalogError::Invalid(
                "a free, trial or promotional tier needs the provider's page as its source URL"
                    .into(),
            ));
        }
        if t.tier.needs_limit_text() && limit.is_none() {
            return Err(CatalogError::Invalid(
                "a daily or monthly free limit needs the limit written down".into(),
            ));
        }
        let unknown = t.tier == AccessTier::Unknown;
        let source = match t.tier {
            AccessTier::Unknown => None,
            AccessTier::Local => Some(Source::Local),
            _ => Some(Source::Manual),
        };
        let now = self.now();
        let mut tx = self.begin_immediate().await?;
        let id = row_id(&mut tx, key).await?;
        sqlx::query(SET_TIER)
            .bind(enum_str(&t.tier)?)
            .bind(if unknown { None } else { limit })
            .bind(source.map(|s| enum_str(&s)).transpose()?)
            .bind(if unknown { None } else { url })
            .bind((!unknown).then(|| ts(t.as_of.unwrap_or(now))))
            .bind(ts(now))
            .bind(id)
            .execute(&mut *tx)
            .await?;
        finish(tx, key).await
    }
}

/// Read the entry back and commit.
async fn finish(
    mut tx: sqlx::Transaction<'static, sqlx::Sqlite>,
    key: &ModelKey,
) -> Result<CatalogEntry> {
    let entry = fetch_entry(&mut tx, key).await?;
    tx.commit().await?;
    entry.ok_or_else(|| CatalogError::NotFound {
        model_id: key.model_id.clone(),
    })
}
