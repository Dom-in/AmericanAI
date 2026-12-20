//! What one task's model calls have used, and what finished tasks like it
//! used: the recorded side of a task's cost preview and spend meter.
//!
//! Only `model_usage` rows count. A cost that was not recorded stays unknown
//! (counted as an unpriced request, never filled in); requests served by a
//! local model are counted apart, because "no per-token charge" is not the
//! same as a metered $0.

use crate::error::{AnalyticsError, AnalyticsResult};
use crate::stats::Distribution;
use aai_core::id::TaskId;
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

/// Recorded model usage of one task, all of its runs together.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TaskSpend {
    /// Every request made for the task, failed ones included.
    pub requests: u64,
    pub failures: u64,
    /// Token counts the providers reported. `input_tokens` is the whole
    /// prompt; the cache figures are the parts of it read from or written to
    /// a prompt cache (requests whose provider reports none add nothing).
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    /// Sum of the recorded costs, in US dollars.
    pub known_cost_usd: f64,
    /// Successful requests to a priced (not local) model with a recorded cost.
    pub priced_requests: u64,
    /// Successful requests with no recorded cost: the price was unknown, so
    /// `known_cost_usd` is only a lower bound when this is above zero.
    pub unpriced_requests: u64,
    /// Successful requests served by a local model: no per-token charge.
    pub local_requests: u64,
    /// Successful requests whose provider reported no token counts.
    pub untokened_requests: u64,
}

impl TaskSpend {
    /// The recorded cost is the whole cost (no request lacks a price).
    pub fn cost_complete(&self) -> bool {
        self.unpriced_requests == 0
    }
}

/// Recorded usage of finished tasks like one task, one sample per task.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskHistory {
    /// Finished tasks the figures come from.
    pub tasks: u64,
    /// Prompt tokens per task (all of its successful requests together).
    pub input_tokens: Distribution,
    pub output_tokens: Distribution,
    /// Successful model requests per task.
    pub requests: Distribution,
}

/// Requests whose model is registered as local and has no user price.
macro_rules! is_local {
    () => {
        "EXISTS (SELECT 1 FROM models m
                 WHERE m.account_id = u.account_id AND m.model_id = u.model_id
                   AND json_valid(m.info) AND json_extract(m.info, '$.pricing.source') = 'local'
                   AND (NOT json_valid(m.overrides) OR json_extract(m.overrides, '$.pricing') IS NULL))"
    };
}

const TASK_SPEND: &str = concat!(
    "SELECT COUNT(*) AS requests,
            COALESCE(SUM(u.success = 0), 0) AS failures,
            COALESCE(SUM(u.input_tokens), 0) AS input_tokens,
            COALESCE(SUM(u.output_tokens), 0) AS output_tokens,
            COALESCE(SUM(u.cache_read_tokens), 0) AS cache_read,
            COALESCE(SUM(u.cache_write_tokens), 0) AS cache_write,
            COALESCE(SUM(u.cost_usd), 0.0) AS cost,
            COALESCE(SUM(u.success = 1 AND u.local), 0) AS local,
            COALESCE(SUM(u.success = 1 AND NOT u.local AND u.cost_usd IS NULL), 0) AS unpriced,
            COALESCE(SUM(u.success = 1 AND NOT u.local AND u.cost_usd IS NOT NULL), 0) AS priced,
            COALESCE(SUM(u.success = 1 AND (u.input_tokens IS NULL OR u.output_tokens IS NULL)), 0) AS untokened
     FROM (SELECT u.*, ",
    is_local!(),
    " AS local FROM model_usage u WHERE u.task_id = ?1) u"
);

/// Finished tasks of one company and category other than task ?3 (none when
/// NULL), newest first, whose every successful request reported its token counts.
const SIMILAR: &str = "SELECT u.task_id,
            SUM(u.success = 1) AS calls,
            COALESCE(SUM(CASE WHEN u.success = 1 THEN u.input_tokens END), 0) AS input,
            COALESCE(SUM(CASE WHEN u.success = 1 THEN u.output_tokens END), 0) AS output,
            SUM(u.success = 1 AND (u.input_tokens IS NULL OR u.output_tokens IS NULL)) AS untokened,
            MAX(t.completed_at) AS done_at
     FROM model_usage u
     JOIN tasks t ON t.id = u.task_id
     WHERE t.company_id = ?1 AND t.category = ?2
       AND t.status = 'completed' AND t.id IS NOT ?3
     GROUP BY u.task_id
     HAVING calls > 0 AND untokened = 0
     ORDER BY done_at DESC, u.task_id
     LIMIT ?4";

pub(crate) async fn task_spend(pool: &SqlitePool, task: TaskId) -> AnalyticsResult<TaskSpend> {
    let r = sqlx::query(TASK_SPEND)
        .bind(task.to_string())
        .fetch_one(pool)
        .await?;
    Ok(TaskSpend {
        requests: count(&r, "requests")?,
        failures: count(&r, "failures")?,
        input_tokens: count(&r, "input_tokens")?,
        output_tokens: count(&r, "output_tokens")?,
        cache_read_tokens: count(&r, "cache_read")?,
        cache_write_tokens: count(&r, "cache_write")?,
        known_cost_usd: r.try_get("cost")?,
        priced_requests: count(&r, "priced")?,
        unpriced_requests: count(&r, "unpriced")?,
        local_requests: count(&r, "local")?,
        untokened_requests: count(&r, "untokened")?,
    })
}

/// `None` when no finished task like this one has fully reported usage.
pub(crate) async fn similar_tasks(
    pool: &SqlitePool,
    task: TaskId,
    limit: u32,
) -> AnalyticsResult<Option<TaskHistory>> {
    let me = sqlx::query("SELECT company_id, category FROM tasks WHERE id = ?")
        .bind(task.to_string())
        .fetch_optional(pool)
        .await?;
    let Some(me) = me else {
        return Ok(None);
    };
    let (company, category): (String, String) =
        (me.try_get("company_id")?, me.try_get("category")?);
    category_history(pool, &company, &category, Some(task), limit).await
}

/// Usage of the newest finished tasks of a company and category, leaving
/// out `except`.
pub(crate) async fn category_history(
    pool: &SqlitePool,
    company: &str,
    category: &str,
    except: Option<TaskId>,
    limit: u32,
) -> AnalyticsResult<Option<TaskHistory>> {
    let rows = sqlx::query(SIMILAR)
        .bind(company)
        .bind(category)
        .bind(except.map(|t| t.to_string()))
        .bind(i64::from(limit))
        .fetch_all(pool)
        .await?;
    let mut input = Vec::with_capacity(rows.len());
    let mut output = Vec::with_capacity(rows.len());
    let mut calls = Vec::with_capacity(rows.len());
    for r in &rows {
        input.push(count(r, "input")? as f64);
        output.push(count(r, "output")? as f64);
        calls.push(count(r, "calls")? as f64);
    }
    let (Some(input_tokens), Some(output_tokens), Some(requests)) = (
        Distribution::from_samples(input),
        Distribution::from_samples(output),
        Distribution::from_samples(calls),
    ) else {
        return Ok(None);
    };
    Ok(Some(TaskHistory {
        tasks: rows.len() as u64,
        input_tokens,
        output_tokens,
        requests,
    }))
}

fn count(r: &sqlx::sqlite::SqliteRow, col: &str) -> AnalyticsResult<u64> {
    let n: i64 = r.try_get(col)?;
    u64::try_from(n)
        .map_err(|_| AnalyticsError::corrupt("model_usage", format!("negative {col}: {n}")))
}
