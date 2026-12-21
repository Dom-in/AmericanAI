//! Usage records. Every model request the gateway makes is recorded here; all
//! usage and cost analytics derive from these rows (never from estimates).

use crate::effort::{Effort, EffortUse};
use aai_core::id::{AccountId, EmployeeId, RunId, TaskId};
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
    /// The run whose step made this request, for the run's per-step trace.
    #[serde(default)]
    pub run_id: Option<RunId>,
    /// The step number (1-based) the request was made for.
    #[serde(default)]
    pub run_step: Option<u32>,
    /// Who clicked, when a person did: `Some(true)` the owner, `Some(false)`
    /// another signed-in person (an admin, a member, a paired device).
    /// `None`: nobody clicked; the app or an employee asked. A personal plan
    /// (a ChatGPT plan) answers a person only when it is the owner.
    #[serde(default)]
    pub by_owner: Option<bool>,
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
             cost_usd, latency_ms, success, error_kind, error_message, cache_read_tokens, cache_write_tokens, run_id, run_step)
             VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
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
        .bind(r.ctx.run_id.map(|id| id.to_string()))
        .bind(r.ctx.run_step.map(i64::from))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Keep which thinking level a call asked for and which one `model` was
    /// sent (aai-storage migration 0106).
    pub async fn record_effort(
        &self,
        account: AccountId,
        model: &str,
        ctx: &CallContext,
        effort: EffortUse,
    ) -> Result<(), StorageError> {
        sqlx::query(
            "INSERT INTO model_call_effort (id, at, account_id, model_id, employee_id, task_id, asked, used)
             VALUES (?,?,?,?,?,?,?,?)",
        )
        .bind(uuid_v7())
        .bind(ts(aai_core::now()))
        .bind(account.to_string())
        .bind(model)
        .bind(ctx.employee_id.map(|e| e.to_string()))
        .bind(ctx.task_id.map(|t| t.to_string()))
        .bind(effort.asked.as_str())
        .bind(effort.used.map(Effort::as_str))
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

/// One model request a run step made, exactly as recorded. Every `None`
/// means the provider did not report the value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunStepUsage {
    pub step: u32,
    pub at: DateTime<Utc>,
    pub account_id: AccountId,
    pub model_id: String,
    pub input_tokens: Option<u32>,
    pub output_tokens: Option<u32>,
    pub cache_read_tokens: Option<u32>,
    pub cache_write_tokens: Option<u32>,
    pub cost_usd: Option<f64>,
    pub latency_ms: u64,
    pub success: bool,
    pub error_kind: Option<String>,
}

impl UsageRepo {
    /// Every request recorded for `run`, by step and then time.
    pub async fn for_run(&self, run: RunId) -> Result<Vec<RunStepUsage>, StorageError> {
        let rows = sqlx::query(
            "SELECT run_step, at, account_id, model_id, input_tokens, output_tokens, cache_read_tokens,
                    cache_write_tokens, cost_usd, latency_ms, success, error_kind
             FROM model_usage WHERE run_id = ? AND run_step IS NOT NULL ORDER BY run_step, at, id",
        )
        .bind(run.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(step_usage_from).collect()
    }
}

fn step_usage_from(r: &sqlx::sqlite::SqliteRow) -> Result<RunStepUsage, StorageError> {
    let corrupt = |what: &str, v: String| StorageError::Corrupt(format!("model_usage {what} {v}"));
    let count = |col: &str| -> Result<Option<u32>, StorageError> {
        r.get::<Option<i64>, _>(col)
            .map(|n| u32::try_from(n).map_err(|_| corrupt(col, n.to_string())))
            .transpose()
    };
    let step: i64 = r.get("run_step");
    let account: String = r.get("account_id");
    let latency: i64 = r.get("latency_ms");
    Ok(RunStepUsage {
        step: u32::try_from(step).map_err(|_| corrupt("run_step", step.to_string()))?,
        at: aai_storage::parse_ts(r.get("at"))?,
        account_id: account
            .parse()
            .map_err(|_| corrupt("account_id", account.clone()))?,
        model_id: r.get("model_id"),
        input_tokens: count("input_tokens")?,
        output_tokens: count("output_tokens")?,
        cache_read_tokens: count("cache_read_tokens")?,
        cache_write_tokens: count("cache_write_tokens")?,
        cost_usd: r.get("cost_usd"),
        latency_ms: u64::try_from(latency)
            .map_err(|_| corrupt("latency_ms", latency.to_string()))?,
        success: r.get("success"),
        error_kind: r.get("error_kind"),
    })
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use aai_storage::Db;

    fn record(ctx: CallContext, success: bool) -> UsageRecord {
        UsageRecord {
            account_id: AccountId::new(),
            model_id: "m".into(),
            ctx,
            input_tokens: success.then_some(100),
            output_tokens: success.then_some(10),
            cache_read_tokens: None,
            cache_write_tokens: Some(5),
            cost_usd: None,
            latency_ms: 250,
            success,
            error_kind: (!success).then(|| "rate_limited".into()),
            error_message: None,
        }
    }

    #[tokio::test]
    async fn requests_are_read_back_by_run_and_step_as_recorded() {
        let db = Db::open_in_memory().await.unwrap();
        let repo = UsageRepo::new(db.pool().clone());
        let run = RunId::new();
        let step = |n| CallContext {
            run_id: Some(run),
            run_step: Some(n),
            ..Default::default()
        };
        repo.record(&record(step(2), true)).await.unwrap();
        repo.record(&record(step(1), false)).await.unwrap();
        repo.record(&record(step(1), true)).await.unwrap();
        // Not a run step, and another run: neither belongs to this trace.
        repo.record(&record(CallContext::default(), true))
            .await
            .unwrap();
        let other = CallContext {
            run_id: Some(RunId::new()),
            run_step: Some(1),
            ..Default::default()
        };
        repo.record(&record(other, true)).await.unwrap();

        let rows = repo.for_run(run).await.unwrap();
        assert_eq!(rows.iter().map(|r| r.step).collect::<Vec<_>>(), [1, 1, 2]);
        assert!(!rows[0].success);
        assert_eq!(rows[0].error_kind.as_deref(), Some("rate_limited"));
        assert_eq!(rows[0].input_tokens, None);
        assert_eq!(rows[1].input_tokens, Some(100));
        assert_eq!(rows[1].cache_read_tokens, None);
        assert_eq!(rows[1].cache_write_tokens, Some(5));
        assert_eq!(rows[1].cost_usd, None);
        assert_eq!(rows[1].latency_ms, 250);
    }
}
