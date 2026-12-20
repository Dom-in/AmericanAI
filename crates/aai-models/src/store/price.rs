//! A model's list price, for estimates that are not billed through an
//! account (an external CLI run, say). Only recorded prices are used: a
//! provider-wide entry first, then the latest-dated price an account entry
//! of that provider carries. Only US-dollar prices count, since the
//! estimate is shown in dollars. No price means no estimate, never zero.

use super::{CatalogStore, ENTRY_COLS, entry_from_row};
use crate::codec::enum_str;
use crate::error::Result;
use crate::types::{PROVIDER_WIDE, PriceInfo};
use aai_gateway::ProviderKind;

impl CatalogStore {
    pub async fn list_price(
        &self,
        provider: ProviderKind,
        model_id: &str,
    ) -> Result<Option<PriceInfo>> {
        let sql = format!(
            "SELECT {ENTRY_COLS} FROM model_catalog m
             WHERE m.provider = ? AND m.model_id = ? AND m.price_input IS NOT NULL AND m.price_currency = 'USD'
             ORDER BY (m.scope_key = ?) DESC, m.price_as_of DESC, m.id
             LIMIT 1"
        );
        let row = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(enum_str(&provider)?)
            .bind(model_id)
            .bind(PROVIDER_WIDE)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row
            .as_ref()
            .map(entry_from_row)
            .transpose()?
            .and_then(|e| e.pricing))
    }
}
