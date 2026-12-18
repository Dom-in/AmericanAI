//! Manual registration, for providers without a model list endpoint, and
//! owner edits of a model's details. Everything entered here has source
//! `manual` and is never overwritten by discovery.

use super::sync::{SET_PRICE, SET_TIER};
use super::{CatalogStore, fetch_entry, row_id, write_capabilities};
use crate::codec::{self, enum_str};
use crate::error::{CatalogError, Result};
use crate::infer;
use crate::types::{
    AccessTier, Capability, CapabilitySet, CapabilityValue, CatalogEntry, ModelKey, Scope, Source,
};
use aai_gateway::Support;
use aai_storage::ts;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ManualModel {
    pub model_id: String,
    /// Defaults to the model id.
    pub display_name: Option<String>,
    pub context_window: Option<u32>,
    pub max_output_tokens: Option<u32>,
    /// Capabilities the owner knows. Others stay unknown (or inferred from the name).
    #[serde(default)]
    pub capabilities: Vec<(Capability, Support)>,
}

/// A change to a model's details. `None` (JSON: field absent) leaves a field
/// as it is; for the double options, JSON `null` (`Some(None)`) clears it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ManualPatch {
    pub display_name: Option<String>,
    /// `Some(None)` clears the value.
    #[serde(
        default,
        deserialize_with = "crate::types::tristate",
        skip_serializing_if = "Option::is_none"
    )]
    pub context_window: Option<Option<u32>>,
    #[serde(
        default,
        deserialize_with = "crate::types::tristate",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_output_tokens: Option<Option<u32>>,
    /// Set by the owner (source manual).
    #[serde(default)]
    pub capabilities: Vec<(Capability, Support)>,
}

fn positive(field: &str, v: Option<u32>) -> Result<Option<i64>> {
    match v {
        Some(0) => Err(CatalogError::Invalid(format!("{field} must be positive"))),
        other => Ok(other.map(i64::from)),
    }
}

const INSERT_MANUAL: &str = "INSERT INTO model_catalog (provider, account_id, scope_key, model_id, family, display_name,
       context_window, max_output_tokens, local, origin, details_manual, available, first_seen_at, updated_at)
     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 'manual', 1, 1, ?, ?) RETURNING id";

impl CatalogStore {
    /// Register a model by hand. Fails if the scope already has it.
    pub async fn add_manual(&self, scope: Scope, m: &ManualModel) -> Result<CatalogEntry> {
        let model_id = codec::model_id(&m.model_id)?;
        let name = codec::opt_text("display name", m.display_name.as_deref())?
            .unwrap_or_else(|| model_id.clone());
        let ctx = positive("context window", m.context_window)?;
        let max_out = positive("max output tokens", m.max_output_tokens)?;
        let now = self.now();
        let key = ModelKey::new(scope, model_id.clone());
        let mut tx = self.begin_immediate().await?;
        if fetch_entry(&mut tx, &key).await?.is_some() {
            return Err(CatalogError::Duplicate { model_id });
        }
        let id: i64 = sqlx::query_scalar(INSERT_MANUAL)
            .bind(enum_str(&scope.provider())?)
            .bind(scope.account_id().map(|a| a.to_string()))
            .bind(scope.key())
            .bind(&model_id)
            .bind(self.families.detect(&model_id))
            .bind(&name)
            .bind(ctx)
            .bind(max_out)
            .bind(scope.is_local())
            .bind(ts(now))
            .bind(ts(now))
            .fetch_one(&mut *tx)
            .await?;
        let mut caps = CapabilitySet::default();
        for (c, s) in &m.capabilities {
            caps.set(*c, CapabilityValue::new(*s, Source::Manual));
        }
        // Unstated capabilities stay unknown (not manual), so a later listing
        // that does report them can fill them in.
        infer::fill_unknown(&mut caps, &model_id);
        write_capabilities(&mut tx, id, &caps, false).await?;
        if scope.is_local() {
            sqlx::query(SET_PRICE)
                .bind(0.0)
                .bind(0.0)
                .bind(None::<f64>)
                .bind("USD")
                .bind(enum_str(&Source::Local)?)
                .bind(None::<String>)
                .bind(ts(now))
                .bind(ts(now))
                .bind(id)
                .execute(&mut *tx)
                .await?;
            sqlx::query(SET_TIER)
                .bind(enum_str(&AccessTier::Local)?)
                .bind(None::<String>)
                .bind(enum_str(&Source::Local)?)
                .bind(None::<String>)
                .bind(ts(now))
                .bind(ts(now))
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        let entry = fetch_entry(&mut tx, &key).await?;
        tx.commit().await?;
        entry.ok_or(CatalogError::NotFound { model_id })
    }

    /// Edit a model's details (manual or discovered). Edited name, context and
    /// max output are pinned: discovery no longer changes them.
    pub async fn edit_model(&self, key: &ModelKey, patch: &ManualPatch) -> Result<CatalogEntry> {
        let name = match &patch.display_name {
            Some(n) => Some(
                codec::opt_text("display name", Some(n))?
                    .ok_or_else(|| CatalogError::Invalid("display name is empty".into()))?,
            ),
            None => None,
        };
        let ctx = patch
            .context_window
            .map(|v| positive("context window", v))
            .transpose()?;
        let max_out = patch
            .max_output_tokens
            .map(|v| positive("max output tokens", v))
            .transpose()?;
        let details = name.is_some() || ctx.is_some() || max_out.is_some();
        let now = ts(self.now());
        let mut tx = self.begin_immediate().await?;
        let id = row_id(&mut tx, key).await?;
        if details {
            sqlx::query(
                "UPDATE model_catalog SET details_manual = 1,
                   display_name = COALESCE(?, display_name),
                   context_window = CASE WHEN ? THEN ? ELSE context_window END,
                   max_output_tokens = CASE WHEN ? THEN ? ELSE max_output_tokens END,
                   updated_at = ? WHERE id = ?",
            )
            .bind(&name)
            .bind(ctx.is_some())
            .bind(ctx.flatten())
            .bind(max_out.is_some())
            .bind(max_out.flatten())
            .bind(&now)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        }
        for (c, s) in &patch.capabilities {
            sqlx::query(
                "INSERT INTO model_capabilities (catalog_id, capability, support, source) VALUES (?, ?, ?, 'manual')
                 ON CONFLICT(catalog_id, capability) DO UPDATE SET support = excluded.support, source = 'manual'",
            )
            .bind(id)
            .bind(enum_str(c)?)
            .bind(enum_str(s)?)
            .execute(&mut *tx)
            .await?;
        }
        if !patch.capabilities.is_empty() {
            sqlx::query("UPDATE model_catalog SET updated_at = ? WHERE id = ?")
                .bind(&now)
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        let entry = fetch_entry(&mut tx, key).await?;
        tx.commit().await?;
        entry.ok_or_else(|| CatalogError::NotFound {
            model_id: key.model_id.clone(),
        })
    }

    /// Let discovery manage name, context and max output again.
    pub async fn unpin_details(&self, key: &ModelKey) -> Result<()> {
        let mut tx = self.begin_immediate().await?;
        let id = row_id(&mut tx, key).await?;
        sqlx::query("UPDATE model_catalog SET details_manual = 0, updated_at = ? WHERE id = ? AND origin = 'discovered'")
            .bind(ts(self.now()))
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Forget the owner's value for one capability: it becomes unknown until
    /// the next listing (or the name) says otherwise.
    pub async fn reset_capability(&self, key: &ModelKey, capability: Capability) -> Result<()> {
        let mut tx = self.begin_immediate().await?;
        let id = row_id(&mut tx, key).await?;
        sqlx::query(
            "UPDATE model_capabilities SET support = 'unknown', source = 'provider_api'
             WHERE catalog_id = ? AND capability = ?",
        )
        .bind(id)
        .bind(enum_str(&capability)?)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Remove a manual entry. Discovered models cannot be removed (they would
    /// come back with the next listing): disable them instead.
    pub async fn remove_manual(&self, key: &ModelKey) -> Result<()> {
        let mut tx = self.begin_immediate().await?;
        let origin: Option<String> = sqlx::query_scalar(
            "SELECT origin FROM model_catalog WHERE provider = ? AND scope_key = ? AND model_id = ?",
        )
        .bind(enum_str(&key.scope.provider())?)
        .bind(key.scope.key())
        .bind(&key.model_id)
        .fetch_optional(&mut *tx)
        .await?;
        match origin.as_deref() {
            None => Err(CatalogError::NotFound {
                model_id: key.model_id.clone(),
            }),
            Some("manual") => {
                sqlx::query(
                    "DELETE FROM model_catalog WHERE provider = ? AND scope_key = ? AND model_id = ?",
                )
                .bind(enum_str(&key.scope.provider())?)
                .bind(key.scope.key())
                .bind(&key.model_id)
                .execute(&mut *tx)
                .await?;
                tx.commit().await?;
                Ok(())
            }
            Some(_) => Err(CatalogError::NotManual {
                model_id: key.model_id.clone(),
                action: "removed",
            }),
        }
    }
}
