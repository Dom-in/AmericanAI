//! Usage records. Every model request the gateway makes is recorded here; all
//! usage and cost analytics derive from these rows (never from estimates).

use aai_core::id::{AccountId, EmployeeId, TaskId};
use aai_storage::{StorageError, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CallContext {
    pub employee_id: Option<EmployeeId>,
    pub task_id: Option<TaskId>,
    /// Short label, e.g. "chat", "plan", "connection_test".
    pub purpose: Option<String>,
}

#[derive(Debug, Clone)]
pub struct UsageRecord {
    pub account_id: AccountId,
    pub model_id: String,
    pub ctx: CallContext,
    pub input_tokens: Option<u32>,
    pub output_tokens: Option<u32>,
    /// Parts of `input_tokens` read from / written to the prompt cache.
    /// `None` when the provider did not report them.
    pub cache_read_tokens: Option<u32>,
    pub cache_write_tokens: Option<u32>,
    pub cost_usd: Option<f64>,
    pub latency_ms: u64,
    pub success: bool,
    pub error_kind: Option<String>,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UsageSummary {
    pub requests: i64,
    pub failures: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    /// Sum of costs that are known.
    pub known_cost_usd: f64,
    /// Requests whose cost is unknown (pricing not reported/configured).
    pub requests_with_unknown_cost: i64,
    /// Sum of the cache reads providers reported (part of `input_tokens`).
    /// Requests whose provider reports none add nothing.
    #[serde(default)]
    pub cache_read_tokens: i64,
    /// Sum of the cache writes providers reported (part of `input_tokens`).
    #[serde(default)]
    pub cache_write_tokens: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageBreakdown {
    pub key: String,
    pub summary: UsageSummary,
}

#[derive(Clone)]
pub struct UsageRepo {
    pool: SqlitePool,
}

impl UsageRepo {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn record(&self, r: &UsageRecord) -> Result<(), StorageError> {
        sqlx::query(
            "INSERT INTO model_usage (id, at, account_id, model_id, employee_id, task_id, purpose, input_tokens, output_tokens,
             cost_usd, latency_ms, success, error_kind, error_message, cache_read_tokens, cache_write_tokens)
             VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
        )
        .bind(uuid_v7())
        .bind(ts(aai_core::now()))
        .bind(r.account_id.to_string())
        .bind(&r.model_id)
        .bind(r.ctx.employee_id.map(|e| e.to_string()))
        .bind(r.ctx.task_id.map(|t| t.to_string()))
        .bind(&r.ctx.purpose)
        .bind(r.input_tokens.map(i64::from))
        .bind(r.output_tokens.map(i64::from))
        .bind(r.cost_usd)
        .bind(r.latency_ms as i64)
        .bind(r.success)
        .bind(&r.error_kind)
        .bind(&r.error_message)
        .bind(r.cache_read_tokens.map(i64::from))
        .bind(r.cache_write_tokens.map(i64::from))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn summary(
        &self,
        since: DateTime<Utc>,
        account: Option<AccountId>,
    ) -> Result<UsageSummary, StorageError> {
        let r = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {AGG} FROM model_usage WHERE at >= ?1 AND (?2 IS NULL OR account_id = ?2)"
        )))
        .bind(ts(since))
        .bind(account.map(|a| a.to_string()))
        .fetch_one(&self.pool)
        .await?;
        Ok(summary_from(&r))
    }

    /// Usage grouped by account, model or employee.
    pub async fn breakdown(
        &self,
        since: DateTime<Utc>,
        by: UsageGroup,
    ) -> Result<Vec<UsageBreakdown>, StorageError> {
        let col = match by {
            UsageGroup::Account => "account_id",
            UsageGroup::Model => "model_id",
            UsageGroup::Employee => "COALESCE(employee_id, '')",
        };
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!("SELECT {col} AS k, {AGG} FROM model_usage WHERE at >= ? GROUP BY k ORDER BY COUNT(*) DESC")))
            .bind(ts(since))
            .fetch_all(&self.pool)
            .await?;
        Ok(rows
            .iter()
            .map(|r| UsageBreakdown {
                key: r.get("k"),
                summary: summary_from(r),
            })
            .collect())
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageGroup {
    Account,
    Model,
    Employee,
}

const AGG: &str = "COUNT(*) AS requests, COALESCE(SUM(success = 0), 0) AS failures,
    COALESCE(SUM(input_tokens), 0) AS input_tokens, COALESCE(SUM(output_tokens), 0) AS output_tokens,
    COALESCE(SUM(cost_usd), 0.0) AS cost, COALESCE(SUM(success = 1 AND cost_usd IS NULL), 0) AS unknown_cost,
    COALESCE(SUM(cache_read_tokens), 0) AS cache_read, COALESCE(SUM(cache_write_tokens), 0) AS cache_write";

fn summary_from(r: &sqlx::sqlite::SqliteRow) -> UsageSummary {
    UsageSummary {
        requests: r.get("requests"),
        failures: r.get("failures"),
        input_tokens: r.get("input_tokens"),
        output_tokens: r.get("output_tokens"),
        known_cost_usd: r.get("cost"),
        requests_with_unknown_cost: r.get("unknown_cost"),
        cache_read_tokens: r.get("cache_read"),
        cache_write_tokens: r.get("cache_write"),
    }
}

fn uuid_v7() -> String {
    aai_core::id::EventId::new().to_string()
}
