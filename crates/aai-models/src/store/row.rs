//! Mapping `model_catalog` rows (alias `m`) to [`CatalogEntry`].

use crate::codec::parse_enum;
use crate::error::{CatalogError, Result};
use crate::types::{
    CapabilitySet, CapabilityValue, CatalogEntry, OwnerSettings, PriceInfo, TierInfo,
};
use aai_core::id::{AccountId, CompanyId};
use aai_storage::{StorageError, parse_ts};
use chrono::{DateTime, Utc};
use sqlx::Row;
use sqlx::sqlite::SqliteRow;

/// Columns of one entry, capabilities folded into a JSON array.
pub(crate) const ENTRY_COLS: &str = "m.id, m.provider, m.account_id, m.model_id, m.family, m.display_name, \
     m.context_window, m.max_output_tokens, m.local, m.origin, m.details_manual, \
     m.price_input, m.price_output, m.price_cached_input, m.price_currency, m.price_source, m.price_source_url, m.price_as_of, \
     m.access_tier, m.tier_limit_text, m.tier_source, m.tier_source_url, m.tier_as_of, \
     m.enabled, m.favourite, m.max_tokens_per_request, m.allowed_companies, m.priority, \
     m.available, m.unavailable_since, m.first_seen_at, m.last_seen_at, m.updated_at, \
     (SELECT json_group_array(json_array(c.capability, c.support, c.source)) \
        FROM model_capabilities c WHERE c.catalog_id = m.id) AS caps";

fn corrupt(what: String) -> CatalogError {
    CatalogError::Storage(StorageError::Corrupt(what))
}

fn opt_ts(r: &SqliteRow, col: &str) -> Result<Option<DateTime<Utc>>> {
    Ok(r.try_get::<Option<String>, _>(col)?
        .map(|s| parse_ts(&s))
        .transpose()?)
}

fn opt_u32(r: &SqliteRow, col: &str) -> Result<Option<u32>> {
    r.try_get::<Option<i64>, _>(col)?
        .map(|n| u32::try_from(n).map_err(|_| corrupt(format!("{col} {n} out of range"))))
        .transpose()
}

fn capabilities(json: &str) -> Result<CapabilitySet> {
    let items: Vec<(String, String, String)> = serde_json::from_str(json)?;
    let mut set = CapabilitySet::default();
    for (cap, support, source) in items {
        set.set(
            parse_enum("capability", &cap)?,
            CapabilityValue::new(
                parse_enum("support", &support)?,
                parse_enum("capability source", &source)?,
            ),
        );
    }
    Ok(set)
}

fn pricing(r: &SqliteRow) -> Result<Option<PriceInfo>> {
    let Some(input) = r.try_get::<Option<f64>, _>("price_input")? else {
        return Ok(None);
    };
    let need = |col: &str| -> Result<String> {
        r.try_get::<Option<String>, _>(col)?
            .ok_or_else(|| corrupt(format!("price without {col}")))
    };
    Ok(Some(PriceInfo {
        input_per_mtok: input,
        output_per_mtok: r
            .try_get::<Option<f64>, _>("price_output")?
            .ok_or_else(|| corrupt("price without output price".into()))?,
        cached_input_per_mtok: r.try_get("price_cached_input")?,
        currency: need("price_currency")?,
        source: parse_enum("price_source", &need("price_source")?)?,
        source_url: r.try_get("price_source_url")?,
        as_of: parse_ts(&need("price_as_of")?)?,
    }))
}

fn tier(r: &SqliteRow) -> Result<TierInfo> {
    Ok(TierInfo {
        tier: parse_enum("access_tier", r.try_get("access_tier")?)?,
        limit_text: r.try_get("tier_limit_text")?,
        source: r
            .try_get::<Option<String>, _>("tier_source")?
            .map(|s| parse_enum("tier_source", &s))
            .transpose()?,
        source_url: r.try_get("tier_source_url")?,
        as_of: opt_ts(r, "tier_as_of")?,
    })
}

fn settings(r: &SqliteRow) -> Result<OwnerSettings> {
    let allowed: Option<Vec<CompanyId>> = r
        .try_get::<Option<String>, _>("allowed_companies")?
        .map(|s| serde_json::from_str(&s))
        .transpose()?;
    Ok(OwnerSettings {
        enabled: r.try_get("enabled")?,
        favourite: r.try_get("favourite")?,
        max_tokens_per_request: opt_u32(r, "max_tokens_per_request")?,
        allowed_companies: allowed,
        priority: r.try_get("priority")?,
    })
}

pub(crate) fn entry_from_row(r: &SqliteRow) -> Result<CatalogEntry> {
    let account_id = r
        .try_get::<Option<String>, _>("account_id")?
        .map(|s| {
            s.parse::<AccountId>()
                .map_err(|_| corrupt(format!("account id {s:?}")))
        })
        .transpose()?;
    Ok(CatalogEntry {
        id: r.try_get("id")?,
        provider: parse_enum("provider", r.try_get("provider")?)?,
        account_id,
        model_id: r.try_get("model_id")?,
        family: r.try_get("family")?,
        display_name: r.try_get("display_name")?,
        context_window: opt_u32(r, "context_window")?,
        max_output_tokens: opt_u32(r, "max_output_tokens")?,
        local: r.try_get("local")?,
        origin: parse_enum("origin", r.try_get("origin")?)?,
        details_manual: r.try_get("details_manual")?,
        capabilities: capabilities(r.try_get("caps")?)?,
        pricing: pricing(r)?,
        access: tier(r)?,
        settings: settings(r)?,
        available: r.try_get("available")?,
        unavailable_since: opt_ts(r, "unavailable_since")?,
        first_seen_at: parse_ts(r.try_get("first_seen_at")?)?,
        last_seen_at: opt_ts(r, "last_seen_at")?,
        updated_at: parse_ts(r.try_get("updated_at")?)?,
    })
}
