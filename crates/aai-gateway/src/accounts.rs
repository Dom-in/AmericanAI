use crate::catalog::ProviderKind;
use aai_core::id::AccountId;
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthMethod {
    ApiKey,
    /// Local or open endpoint.
    None,
    /// The provider's official browser sign-in, with tokens issued to this app.
    Oauth,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthStatus {
    #[default]
    Unknown,
    Healthy,
    /// Recent transient failures (rate limits, 5xx).
    Degraded,
    /// Cannot serve requests: bad credentials, exhausted quota, unreachable.
    Unavailable,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AccountHealth {
    pub status: HealthStatus,
    pub last_success_at: Option<DateTime<Utc>>,
    pub last_error_at: Option<DateTime<Utc>>,
    pub last_error_kind: Option<String>,
    pub last_error: Option<String>,
    pub consecutive_failures: u32,
    /// Router must not use the account before this time.
    pub unavailable_until: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProviderAccount {
    pub id: AccountId,
    pub provider: ProviderKind,
    pub display_name: String,
    pub auth_method: AuthMethod,
    pub base_url: Option<String>,
    /// Whether a secret is stored for this account. The secret itself never leaves the gateway.
    pub has_secret: bool,
    pub account_group: Option<String>,
    /// Lower is preferred.
    pub priority: i64,
    pub enabled: bool,
    pub monthly_limit_usd: Option<f64>,
    /// Model to prefer on this account. `None` is "auto": the router chooses
    /// among the account's discovered models for each request.
    #[serde(default)]
    pub default_model: Option<String>,
    pub health: AccountHealth,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl ProviderAccount {
    pub fn effective_base_url(&self) -> Option<String> {
        self.base_url.clone().or_else(|| {
            self.provider
                .descriptor()
                .default_base_url
                .map(str::to_string)
        })
    }

    pub fn secret_ref(&self) -> String {
        secret_ref(self.id)
    }

    pub fn is_usable_at(&self, now: DateTime<Utc>) -> bool {
        self.enabled && self.health.unavailable_until.is_none_or(|t| t <= now)
    }
}

pub fn secret_ref(id: AccountId) -> String {
    format!("account:{id}")
}

#[derive(Clone)]
pub struct AccountRepo {
    pool: SqlitePool,
}

const COLS: &str = "id, provider, display_name, auth_method, base_url, secret_ref, account_group, priority, enabled, monthly_limit_usd, health, created_at, updated_at, default_model";

impl AccountRepo {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn insert(&self, a: &ProviderAccount) -> Result<(), StorageError> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO provider_accounts ({COLS}) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?)"
        )))
        .bind(a.id.to_string())
        .bind(enum_str(&a.provider)?)
        .bind(&a.display_name)
        .bind(enum_str(&a.auth_method)?)
        .bind(&a.base_url)
        .bind(a.has_secret.then(|| a.secret_ref()))
        .bind(&a.account_group)
        .bind(a.priority)
        .bind(a.enabled)
        .bind(a.monthly_limit_usd)
        .bind(serde_json::to_string(&a.health)?)
        .bind(ts(a.created_at))
        .bind(ts(a.updated_at))
        .bind(&a.default_model)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn update(&self, a: &ProviderAccount) -> Result<(), StorageError> {
        sqlx::query(
            "UPDATE provider_accounts SET display_name=?, base_url=?, secret_ref=?, account_group=?, priority=?, enabled=?,
             monthly_limit_usd=?, health=?, default_model=?, updated_at=? WHERE id=?",
        )
        .bind(&a.display_name)
        .bind(&a.base_url)
        .bind(a.has_secret.then(|| a.secret_ref()))
        .bind(&a.account_group)
        .bind(a.priority)
        .bind(a.enabled)
        .bind(a.monthly_limit_usd)
        .bind(serde_json::to_string(&a.health)?)
        .bind(&a.default_model)
        .bind(ts(aai_core::now()))
        .bind(a.id.to_string())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn set_health(&self, id: AccountId, h: &AccountHealth) -> Result<(), StorageError> {
        sqlx::query("UPDATE provider_accounts SET health=? WHERE id=?")
            .bind(serde_json::to_string(h)?)
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn delete(&self, id: AccountId) -> Result<bool, StorageError> {
        let r = sqlx::query("DELETE FROM provider_accounts WHERE id=?")
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn get(&self, id: AccountId) -> Result<Option<ProviderAccount>, StorageError> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM provider_accounts WHERE id=?"
        )))
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(|r| from_row(&r)).transpose()
    }

    pub async fn list(&self) -> Result<Vec<ProviderAccount>, StorageError> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM provider_accounts ORDER BY priority, created_at"
        )))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(from_row).collect()
    }
}

pub(crate) fn enum_str<T: Serialize>(v: &T) -> Result<String, StorageError> {
    Ok(serde_json::to_value(v)?
        .as_str()
        .unwrap_or_default()
        .to_string())
}

pub(crate) fn enum_parse<T: serde::de::DeserializeOwned>(s: String) -> Result<T, StorageError> {
    Ok(serde_json::from_value(serde_json::Value::String(s))?)
}

fn from_row(r: &sqlx::sqlite::SqliteRow) -> Result<ProviderAccount, StorageError> {
    let id: String = r.get("id");
    Ok(ProviderAccount {
        id: id
            .parse()
            .map_err(|_| StorageError::Corrupt(format!("account id {id}")))?,
        provider: enum_parse(r.get("provider"))?,
        display_name: r.get("display_name"),
        auth_method: enum_parse(r.get("auth_method"))?,
        base_url: r.get("base_url"),
        has_secret: r.get::<Option<String>, _>("secret_ref").is_some(),
        account_group: r.get("account_group"),
        priority: r.get("priority"),
        enabled: r.get("enabled"),
        monthly_limit_usd: r.get("monthly_limit_usd"),
        default_model: r.get("default_model"),
        health: serde_json::from_str(r.get("health"))?,
        created_at: parse_ts(r.get("created_at"))?,
        updated_at: parse_ts(r.get("updated_at"))?,
    })
}
