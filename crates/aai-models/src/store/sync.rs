//! Discovery sync: apply a provider's fresh model listing to the catalogue.
//!
//! * Listed models are inserted (first_seen = now) or refreshed.
//! * Discovered models missing from the latest *successful* listing are kept,
//!   marked unavailable since now; settings and favourites stay.
//! * A failed listing only records the failure. It never marks anything gone.
//! * Values the owner entered (manual capabilities, prices, tiers, details)
//!   are never overwritten by discovery.

use super::{CatalogStore, write_capabilities};
use crate::codec::{self, enum_str};
use crate::error::Result;
use crate::infer;
use crate::types::{AccessTier, Capability, CapabilitySet, CapabilityValue, Scope, Source};
use aai_gateway::{InfoSource, ModelInfo, Support};
use aai_storage::ts;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqliteConnection};
use std::collections::{HashMap, HashSet};
use std::fmt::Display;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SkippedModel {
    pub model_id: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncReport {
    pub scope: Scope,
    /// Valid, distinct models in the listing.
    pub listed: usize,
    pub added: Vec<String>,
    pub refreshed: usize,
    /// Previously unavailable, listed again.
    pub returned: Vec<String>,
    pub marked_unavailable: Vec<String>,
    /// Listing entries that could not be stored (invalid or duplicate ids).
    pub skipped: Vec<SkippedModel>,
    /// Models whose listed price was negative or not a number: stored without a price.
    pub rejected_prices: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum SyncOutcome {
    Applied(SyncReport),
    /// Nothing in the catalogue changed.
    ListingFailed {
        error: String,
    },
}

struct Existing {
    id: i64,
    discovered: bool,
    available: bool,
    price_manual: bool,
    tier_manual: bool,
}

const UPDATE_LISTED: &str = "UPDATE model_catalog SET family = ?, local = ?, origin = 'discovered',
       display_name = CASE WHEN details_manual = 1 THEN display_name ELSE ? END,
       context_window = CASE WHEN details_manual = 1 THEN context_window ELSE COALESCE(?, context_window) END,
       max_output_tokens = CASE WHEN details_manual = 1 THEN max_output_tokens ELSE COALESCE(?, max_output_tokens) END,
       available = 1, unavailable_since = NULL, last_seen_at = ?, updated_at = ?
     WHERE id = ?";
const INSERT_LISTED: &str = "INSERT INTO model_catalog (provider, account_id, scope_key, model_id, family, display_name,
       context_window, max_output_tokens, local, origin, available, first_seen_at, last_seen_at, updated_at)
     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 'discovered', 1, ?, ?, ?) RETURNING id";
pub(crate) const SET_PRICE: &str = "UPDATE model_catalog SET price_input = ?, price_output = ?, price_cached_input = ?,
       price_currency = ?, price_source = ?, price_source_url = ?, price_as_of = ?, updated_at = ? WHERE id = ?";
pub(crate) const SET_TIER: &str =
    "UPDATE model_catalog SET access_tier = ?, tier_limit_text = ?, tier_source = ?,
       tier_source_url = ?, tier_as_of = ?, updated_at = ? WHERE id = ?";
const MARK_GONE: &str =
    "UPDATE model_catalog SET available = 0, unavailable_since = ?, updated_at = ? WHERE id = ?";
const LISTING_OK: &str = "INSERT INTO model_catalog_listings (provider, scope_key, account_id, last_attempt_at,
       last_success_at, consecutive_failures, last_count) VALUES (?, ?, ?, ?, ?, 0, ?)
     ON CONFLICT(provider, scope_key) DO UPDATE SET last_attempt_at = excluded.last_attempt_at,
       last_success_at = excluded.last_success_at, consecutive_failures = 0, last_count = excluded.last_count";

/// Capabilities as the provider reported them, unknowns filled from the name.
fn listed_capabilities(m: &ModelInfo) -> CapabilitySet {
    let c = &m.capabilities;
    let reported = [
        (Capability::Streaming, c.streaming),
        (Capability::Tools, c.tools),
        (Capability::Vision, c.vision),
        (Capability::StructuredOutput, c.structured_output),
        (Capability::Reasoning, c.reasoning),
        (Capability::Embeddings, c.embeddings),
        (Capability::Audio, c.audio_input),
    ];
    let mut set = CapabilitySet::default();
    for (cap, support) in reported {
        if support != Support::Unknown {
            set.set(cap, CapabilityValue::new(support, Source::ProviderApi));
        }
    }
    infer::fill_unknown(&mut set, &m.model_id);
    set
}

impl CatalogStore {
    /// Apply a listing result: a success syncs, a failure is only recorded.
    pub async fn sync<E: Display>(
        &self,
        scope: Scope,
        listing: std::result::Result<&[ModelInfo], E>,
    ) -> Result<SyncOutcome> {
        match listing {
            Ok(models) => Ok(SyncOutcome::Applied(
                self.apply_listing(scope, models).await?,
            )),
            Err(e) => {
                let error = e.to_string();
                self.record_listing_failure(scope, &error).await?;
                Ok(SyncOutcome::ListingFailed { error })
            }
        }
    }

    /// Apply a successful listing (see the module docs).
    pub async fn apply_listing(&self, scope: Scope, models: &[ModelInfo]) -> Result<SyncReport> {
        let now = self.now();
        let mut report = SyncReport {
            scope,
            listed: 0,
            added: vec![],
            refreshed: 0,
            returned: vec![],
            marked_unavailable: vec![],
            skipped: vec![],
            rejected_prices: vec![],
        };
        let mut tx = self.begin_immediate().await?;
        let existing = load_existing(&mut tx, scope).await?;
        let mut seen = HashSet::new();
        for m in models {
            let id = match codec::model_id(&m.model_id) {
                Ok(id) => id,
                Err(e) => {
                    report.skipped.push(SkippedModel {
                        model_id: m.model_id.chars().take(80).collect(),
                        reason: e.to_string(),
                    });
                    continue;
                }
            };
            if !seen.insert(id.clone()) {
                report.skipped.push(SkippedModel {
                    model_id: id,
                    reason: "listed more than once; the first entry was used".into(),
                });
                continue;
            }
            let price_ok =
                upsert_listed(self, &mut tx, scope, &id, m, existing.get(&id), now).await?;
            if !price_ok {
                report.rejected_prices.push(id.clone());
            }
            match existing.get(&id) {
                None => report.added.push(id.clone()),
                Some(e) => {
                    report.refreshed += 1;
                    if e.discovered && !e.available {
                        report.returned.push(id.clone());
                    }
                }
            }
        }
        report.listed = seen.len();
        for (model_id, e) in &existing {
            if e.discovered && e.available && !seen.contains(model_id) {
                sqlx::query(MARK_GONE)
                    .bind(ts(now))
                    .bind(ts(now))
                    .bind(e.id)
                    .execute(&mut *tx)
                    .await?;
                report.marked_unavailable.push(model_id.clone());
            }
        }
        report.marked_unavailable.sort();
        sqlx::query(LISTING_OK)
            .bind(enum_str(&scope.provider())?)
            .bind(scope.key())
            .bind(scope.account_id().map(|a| a.to_string()))
            .bind(ts(now))
            .bind(ts(now))
            .bind(report.listed as i64)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(report)
    }
}

async fn load_existing(
    conn: &mut SqliteConnection,
    scope: Scope,
) -> Result<HashMap<String, Existing>> {
    let rows = sqlx::query(
        "SELECT id, model_id, origin, available, price_source, tier_source FROM model_catalog
         WHERE provider = ? AND scope_key = ?",
    )
    .bind(enum_str(&scope.provider())?)
    .bind(scope.key())
    .fetch_all(&mut *conn)
    .await?;
    let mut out = HashMap::with_capacity(rows.len());
    for r in rows {
        out.insert(
            r.try_get("model_id")?,
            Existing {
                id: r.try_get("id")?,
                discovered: r.try_get::<String, _>("origin")? == "discovered",
                available: r.try_get("available")?,
                price_manual: r.try_get::<Option<String>, _>("price_source")?.as_deref()
                    == Some("manual"),
                tier_manual: r.try_get::<Option<String>, _>("tier_source")?.as_deref()
                    == Some("manual"),
            },
        );
    }
    Ok(out)
}

async fn upsert_listed(
    store: &CatalogStore,
    conn: &mut SqliteConnection,
    scope: Scope,
    id: &str,
    m: &ModelInfo,
    existing: Option<&Existing>,
    now: DateTime<Utc>,
) -> Result<bool> {
    let family = store.families.detect(id);
    let local = scope.is_local();
    let name = match codec::clip(m.display_name.trim(), codec::MAX_TEXT) {
        n if n.is_empty() => id.to_string(),
        n => n,
    };
    let row_id = match existing {
        Some(e) => {
            sqlx::query(UPDATE_LISTED)
                .bind(&family)
                .bind(local)
                .bind(&name)
                .bind(m.context_window.map(i64::from))
                .bind(m.max_output_tokens.map(i64::from))
                .bind(ts(now))
                .bind(ts(now))
                .bind(e.id)
                .execute(&mut *conn)
                .await?;
            e.id
        }
        None => {
            sqlx::query_scalar(INSERT_LISTED)
                .bind(enum_str(&scope.provider())?)
                .bind(scope.account_id().map(|a| a.to_string()))
                .bind(scope.key())
                .bind(id)
                .bind(&family)
                .bind(&name)
                .bind(m.context_window.map(i64::from))
                .bind(m.max_output_tokens.map(i64::from))
                .bind(local)
                .bind(ts(now))
                .bind(ts(now))
                .bind(ts(now))
                .fetch_one(&mut *conn)
                .await?
        }
    };
    write_capabilities(conn, row_id, &listed_capabilities(m), true).await?;
    let mut price_ok = true;
    if !existing.is_some_and(|e| e.price_manual) {
        price_ok = write_listed_price(conn, row_id, m, local, now).await?;
    }
    if local && !existing.is_some_and(|e| e.tier_manual) {
        sqlx::query(SET_TIER)
            .bind(enum_str(&AccessTier::Local)?)
            .bind(None::<String>)
            .bind(enum_str(&Source::Local)?)
            .bind(None::<String>)
            .bind(ts(now))
            .bind(ts(now))
            .bind(row_id)
            .execute(&mut *conn)
            .await?;
    }
    Ok(price_ok)
}

/// The listing's price (USD per million tokens, as the gateway reports it),
/// zero for local providers, otherwise none. Never invented. Returns false
/// when the listed price was unusable (and so not stored).
async fn write_listed_price(
    conn: &mut SqliteConnection,
    row_id: i64,
    m: &ModelInfo,
    local: bool,
    now: DateTime<Utc>,
) -> Result<bool> {
    let mut ok = true;
    let price = match (&m.pricing, local) {
        (_, true) => Some((0.0, 0.0, Source::Local)),
        (Some(p), false) if p.source == InfoSource::Provider => {
            ok = codec::price("input", p.input_per_mtok).is_ok()
                && codec::price("output", p.output_per_mtok).is_ok();
            ok.then_some((p.input_per_mtok, p.output_per_mtok, Source::ProviderApi))
        }
        (Some(p), false) if p.source == InfoSource::Local => Some((0.0, 0.0, Source::Local)),
        _ => None,
    };
    let (input, output, source) = match price {
        Some((i, o, s)) => (Some(i), Some(o), Some(enum_str(&s)?)),
        None => (None, None, None),
    };
    let has = input.is_some();
    sqlx::query(SET_PRICE)
        .bind(input)
        .bind(output)
        .bind(None::<f64>)
        .bind(has.then_some("USD"))
        .bind(source)
        .bind(None::<String>)
        .bind(has.then(|| ts(now)))
        .bind(ts(now))
        .bind(row_id)
        .execute(&mut *conn)
        .await?;
    Ok(ok)
}
