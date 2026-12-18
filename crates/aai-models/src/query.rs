//! Searching the catalogue: text search, filters, sorting and bounded pages.
//!
//! The SQL is assembled only from the constant fragments below; every value
//! is a bound parameter. Only active filters are added to the WHERE clause,
//! so SQLite can use the index for each (see `tests/query_plan.rs`).

use crate::codec::enum_str;
use crate::error::{CatalogError, Result};
use crate::store::{CatalogStore, ENTRY_COLS, entry_from_row};
use crate::types::{AccessTier, Capability, CatalogEntry};
use aai_core::id::AccountId;
use aai_gateway::ProviderKind;
use aai_storage::ts;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::Row;

pub const DEFAULT_LIMIT: u32 = 50;
pub const MAX_LIMIT: u32 = 200;
pub const MAX_OFFSET: u32 = 100_000;
pub const MAX_SEARCH_TEXT: usize = 200;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortKey {
    #[default]
    Name,
    /// Largest context window first; unknown last.
    Context,
    /// Cheapest input price first; unknown price last (never treated as free).
    InputPrice,
    /// Most recently first seen first.
    Newest,
    /// Lowest priority number first.
    Priority,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelQuery {
    /// Matches model id, display name or family (case-insensitive substring).
    pub text: Option<String>,
    pub provider: Option<ProviderKind>,
    pub account: Option<AccountId>,
    pub family: Option<String>,
    /// Every listed capability must be a known "yes".
    #[serde(default)]
    pub capabilities: Vec<Capability>,
    pub tier: Option<AccessTier>,
    pub local: Option<bool>,
    pub enabled: Option<bool>,
    pub favourite: Option<bool>,
    pub available: Option<bool>,
    /// First seen at or after this time ("new since last week").
    pub new_since: Option<DateTime<Utc>>,
    #[serde(default)]
    pub sort: SortKey,
    /// Clamped to `1..=MAX_LIMIT`; `None` is [`DEFAULT_LIMIT`].
    pub limit: Option<u32>,
    pub offset: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelPage {
    pub items: Vec<CatalogEntry>,
    /// Matches across all pages.
    pub total: u64,
    pub limit: u32,
    pub offset: u32,
    pub has_more: bool,
}

pub(crate) enum Bind {
    Text(String),
    Int(i64),
}

const W_PROVIDER: &str = "m.provider = ?";
const W_ACCOUNT: &str = "m.account_id = ?";
const W_FAMILY: &str = "m.family = ?";
const W_CAPABILITY: &str = "m.id IN (SELECT c.catalog_id FROM model_capabilities c WHERE c.capability = ? AND c.support = 'yes')";
const W_TIER: &str = "m.access_tier = ?";
const W_LOCAL: &str = "m.local = ?";
const W_ENABLED: &str = "m.enabled = ?";
const W_FAVOURITE: &str = "m.favourite = ?";
const W_AVAILABLE: &str = "m.available = ?";
const W_NEW_SINCE: &str = "m.first_seen_at >= ?";
const W_TEXT: &str = "(m.model_id LIKE ? ESCAPE '\\' OR m.display_name LIKE ? ESCAPE '\\' OR m.family LIKE ? ESCAPE '\\')";

fn order_by(s: SortKey) -> &'static str {
    match s {
        SortKey::Name => "m.display_name COLLATE NOCASE, m.id",
        SortKey::Context => "m.context_window IS NULL, m.context_window DESC, m.id",
        SortKey::InputPrice => "m.price_input IS NULL, m.price_input, m.id",
        SortKey::Newest => "m.first_seen_at DESC, m.id DESC",
        SortKey::Priority => "m.priority, m.display_name COLLATE NOCASE, m.id",
    }
}

/// `%text%` for LIKE, with the wildcard characters escaped.
fn like_pattern(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('%');
    for ch in text.chars() {
        if matches!(ch, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('%');
    out
}

impl ModelQuery {
    pub fn page(&self) -> (u32, u32) {
        let limit = self.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
        (limit, self.offset.unwrap_or(0).min(MAX_OFFSET))
    }

    /// The WHERE clause (or empty) and its bound values.
    pub(crate) fn where_clause(&self) -> Result<(String, Vec<Bind>)> {
        let mut parts: Vec<&'static str> = Vec::new();
        let mut binds = Vec::new();
        let mut flag = |parts: &mut Vec<&'static str>, frag, v: Option<bool>| {
            if let Some(b) = v {
                parts.push(frag);
                binds.push(Bind::Int(i64::from(b)));
            }
        };
        flag(&mut parts, W_LOCAL, self.local);
        flag(&mut parts, W_ENABLED, self.enabled);
        flag(&mut parts, W_FAVOURITE, self.favourite);
        flag(&mut parts, W_AVAILABLE, self.available);
        if let Some(p) = self.provider {
            parts.push(W_PROVIDER);
            binds.push(Bind::Text(enum_str(&p)?));
        }
        if let Some(a) = self.account {
            parts.push(W_ACCOUNT);
            binds.push(Bind::Text(a.to_string()));
        }
        if let Some(f) = self
            .family
            .as_deref()
            .map(str::trim)
            .filter(|f| !f.is_empty())
        {
            parts.push(W_FAMILY);
            binds.push(Bind::Text(f.to_ascii_lowercase()));
        }
        let mut caps = self.capabilities.clone();
        caps.sort();
        caps.dedup();
        for c in caps {
            parts.push(W_CAPABILITY);
            binds.push(Bind::Text(enum_str(&c)?));
        }
        if let Some(t) = self.tier {
            parts.push(W_TIER);
            binds.push(Bind::Text(enum_str(&t)?));
        }
        if let Some(t) = self.new_since {
            parts.push(W_NEW_SINCE);
            binds.push(Bind::Text(ts(t)));
        }
        if let Some(text) = self
            .text
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
        {
            if text.len() > MAX_SEARCH_TEXT {
                return Err(CatalogError::Invalid(format!(
                    "search text is longer than {MAX_SEARCH_TEXT} bytes"
                )));
            }
            let pat = like_pattern(text);
            parts.push(W_TEXT);
            binds.extend([
                Bind::Text(pat.clone()),
                Bind::Text(pat.clone()),
                Bind::Text(pat),
            ]);
        }
        let clause = if parts.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", parts.join(" AND "))
        };
        Ok((clause, binds))
    }

    /// The page query's SQL and values (limit and offset last).
    pub(crate) fn select_sql(&self) -> Result<(String, Vec<Bind>)> {
        let (clause, mut binds) = self.where_clause()?;
        let (limit, offset) = self.page();
        binds.push(Bind::Int(i64::from(limit)));
        binds.push(Bind::Int(i64::from(offset)));
        Ok((
            format!(
                "SELECT {ENTRY_COLS} FROM model_catalog m{clause} ORDER BY {} LIMIT ? OFFSET ?",
                order_by(self.sort)
            ),
            binds,
        ))
    }
}

fn bind_all<'q>(
    mut q: sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments>,
    binds: Vec<Bind>,
) -> sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments> {
    for b in binds {
        q = match b {
            Bind::Text(s) => q.bind(s),
            Bind::Int(i) => q.bind(i),
        };
    }
    q
}

impl CatalogStore {
    /// One page of matching entries plus the total count.
    pub async fn search(&self, q: &ModelQuery) -> Result<ModelPage> {
        let (limit, offset) = q.page();
        let (clause, count_binds) = q.where_clause()?;
        let (sql, binds) = q.select_sql()?;
        let mut conn = self.pool.acquire().await?;
        let total: i64 = bind_all(
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "SELECT COUNT(*) AS n FROM model_catalog m{clause}"
            ))),
            count_binds,
        )
        .fetch_one(&mut *conn)
        .await?
        .try_get("n")?;
        let rows = bind_all(sqlx::query(sqlx::AssertSqlSafe(sql)), binds)
            .fetch_all(&mut *conn)
            .await?;
        let items = rows
            .iter()
            .map(entry_from_row)
            .collect::<Result<Vec<_>>>()?;
        let total = u64::try_from(total).unwrap_or(0);
        Ok(ModelPage {
            has_more: u64::from(offset) + (items.len() as u64) < total,
            items,
            total,
            limit,
            offset,
        })
    }

    /// `EXPLAIN QUERY PLAN` of the page query, one detail line per step.
    /// For diagnostics and the index regression test.
    pub async fn explain(&self, q: &ModelQuery) -> Result<Vec<String>> {
        let (sql, binds) = q.select_sql()?;
        let rows = bind_all(
            sqlx::query(sqlx::AssertSqlSafe(format!("EXPLAIN QUERY PLAN {sql}"))),
            binds,
        )
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| Ok(r.try_get::<String, _>("detail")?))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn like_wildcards_are_escaped() {
        assert_eq!(like_pattern("50%_a\\b"), "%50\\%\\_a\\\\b%");
    }

    #[test]
    fn pages_are_bounded() {
        let q = ModelQuery {
            limit: Some(10_000),
            offset: Some(u32::MAX),
            ..Default::default()
        };
        assert_eq!(q.page(), (MAX_LIMIT, MAX_OFFSET));
        let q = ModelQuery {
            limit: Some(0),
            ..Default::default()
        };
        assert_eq!(q.page(), (1, 0));
        assert_eq!(ModelQuery::default().page(), (DEFAULT_LIMIT, 0));
    }

    #[test]
    fn only_active_filters_reach_the_sql() {
        let (clause, binds) = ModelQuery::default().where_clause().unwrap();
        assert!(clause.is_empty() && binds.is_empty());
        let q = ModelQuery {
            favourite: Some(true),
            capabilities: vec![Capability::Tools, Capability::Tools],
            ..Default::default()
        };
        let (clause, binds) = q.where_clause().unwrap();
        assert_eq!(clause.matches("model_capabilities").count(), 1);
        assert_eq!(binds.len(), 2);
        let long = ModelQuery {
            text: Some("x".repeat(MAX_SEARCH_TEXT + 1)),
            ..Default::default()
        };
        assert!(long.where_clause().is_err());
    }
}
