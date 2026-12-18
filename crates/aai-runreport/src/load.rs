//! Read-only loading of what was recorded about a run. Every query is a
//! constant, bound by parameters and capped by a row limit; a list that hits
//! its cap is reported as truncated, never silently cut.

use crate::ReportError;
use crate::model::{ApprovalRecord, ModelLabel, ModelUsage, RequestTotals};
use aai_core::id::RunId;
use aai_gateway::{Message, Role};
use aai_runtime::{HandoverReport, Run, RunStore, RuntimeError, ToolExecution};
use aai_storage::{Db, StorageError, parse_ts, ts};
use sqlx::{Row, SqlitePool};

/// Most tool calls read for one report.
pub const MAX_EXECUTIONS: i64 = 2000;
/// Most approval requests read for one report.
pub const MAX_APPROVALS: i64 = 200;
/// Most handover reports read for one report.
pub const MAX_HANDOVERS: i64 = 200;
/// How many of the latest transcript messages are searched for the
/// employee's last words when the run delivered no final answer.
pub const MAX_TAIL_MESSAGES: i64 = 20;
/// Most distinct models listed from the usage log.
pub const MAX_MODELS: i64 = 20;

const EXECUTIONS_SQL: &str =
    "SELECT call_id, tool, arguments, effect, status, result, started_at, finished_at
     FROM tool_executions WHERE run_id = ? ORDER BY started_at, call_id LIMIT ?";

const APPROVALS_SQL: &str = "SELECT id, tool, summary, risk, status, decided_by, decision_note, outcome, created_at, decided_at
     FROM tool_approvals WHERE run_id = ? ORDER BY created_at, id LIMIT ?";

const HANDOVERS_SQL: &str = "SELECT report FROM handovers WHERE run_id = ? ORDER BY at, id LIMIT ?";

const TAIL_MESSAGES_SQL: &str =
    "SELECT message FROM run_messages WHERE run_id = ? ORDER BY seq DESC LIMIT ?";

/// Usage rows are not linked to a run id; they are matched by employee, task
/// (or no task) and the run's time window.
const USAGE_TOTALS_SQL: &str = "SELECT COUNT(*) AS requests,
            COALESCE(SUM(success = 0), 0) AS failed,
            SUM(input_tokens) AS input_tokens,
            SUM(output_tokens) AS output_tokens,
            COUNT(cost_usd) AS priced,
            SUM(cost_usd) AS known_usd
     FROM model_usage
     WHERE employee_id = ?1 AND ((?2 IS NULL AND task_id IS NULL) OR task_id = ?2)
       AND at >= ?3 AND at <= ?4";

const MODELS_SEEN_SQL: &str = "SELECT u.account_id, u.model_id, a.provider,
            COUNT(*) AS requests, COALESCE(SUM(u.success = 0), 0) AS failed
     FROM model_usage u LEFT JOIN provider_accounts a ON a.id = u.account_id
     WHERE u.employee_id = ?1 AND ((?2 IS NULL AND u.task_id IS NULL) OR u.task_id = ?2)
       AND u.at >= ?3 AND u.at <= ?4
     GROUP BY u.account_id, u.model_id, a.provider
     ORDER BY MIN(u.at), u.account_id, u.model_id LIMIT ?5";

/// A capped list and whether the cap was reached.
pub struct Capped<T> {
    pub rows: Vec<T>,
    pub truncated: bool,
}

/// Usage-log totals for the run's window.
pub struct UsageTotals {
    pub totals: RequestTotals,
    pub priced: i64,
    pub known_usd: Option<f64>,
}

pub struct Recorded {
    pub run: Run,
    pub executions: Capped<ToolExecution>,
    pub approvals: Capped<ApprovalRecord>,
    pub handovers: Capped<HandoverReport>,
    pub last_message: Option<String>,
    pub usage: UsageTotals,
    pub models_seen: Capped<ModelUsage>,
}

pub async fn load(db: &Db, run_id: RunId) -> Result<Recorded, ReportError> {
    let run = match RunStore::new(db).get(run_id).await {
        Ok(r) => r,
        Err(RuntimeError::RunNotFound(id)) => return Err(ReportError::RunNotFound(id)),
        Err(e) => return Err(ReportError::Runtime(e)),
    };
    let pool = db.pool();
    let id = run_id.to_string();
    let executions = executions(pool, &id).await?;
    let approvals = approvals(pool, &id).await?;
    let handovers = handovers(pool, &id).await?;
    let last_message = match &run.state.result {
        Some(_) => None,
        None => last_assistant_text(pool, &id).await?,
    };
    let window = Window {
        employee: run.employee_id.to_string(),
        task: run.task_id.map(|t| t.to_string()),
        from: ts(run.created_at),
        to: ts(run.finished_at.unwrap_or(run.updated_at)),
    };
    let usage = usage_totals(pool, &window).await?;
    let models_seen = models_seen(pool, &window).await?;
    Ok(Recorded {
        run,
        executions,
        approvals,
        handovers,
        last_message,
        usage,
        models_seen,
    })
}

fn capped<T>(mut rows: Vec<T>, limit: i64) -> Capped<T> {
    let cap = usize::try_from(limit).unwrap_or(usize::MAX);
    let truncated = rows.len() > cap;
    rows.truncate(cap);
    Capped { rows, truncated }
}

fn corrupt(what: &str, v: &str) -> StorageError {
    StorageError::Corrupt(format!("{what}: {v:?}"))
}

fn enum_parse<T: serde::de::DeserializeOwned>(what: &str, s: String) -> Result<T, StorageError> {
    serde_json::from_value(serde_json::Value::String(s.clone())).map_err(|_| corrupt(what, &s))
}

fn opt_ts(s: Option<String>) -> Result<Option<chrono::DateTime<chrono::Utc>>, StorageError> {
    s.map(|s| parse_ts(&s)).transpose()
}

async fn executions(pool: &SqlitePool, run: &str) -> Result<Capped<ToolExecution>, ReportError> {
    let rows = sqlx::query(EXECUTIONS_SQL)
        .bind(run)
        .bind(MAX_EXECUTIONS + 1)
        .fetch_all(pool)
        .await
        .map_err(StorageError::from)?;
    let run_id: RunId = run.parse().map_err(|_| corrupt("run id", run))?;
    let mut out = Vec::with_capacity(rows.len());
    for r in &rows {
        out.push(ToolExecution {
            run_id,
            call_id: r.get("call_id"),
            tool: r.get("tool"),
            arguments: serde_json::from_str(r.get("arguments")).map_err(StorageError::from)?,
            effect: enum_parse("tool effect", r.get("effect"))?,
            status: enum_parse("execution status", r.get("status"))?,
            result: r
                .get::<Option<String>, _>("result")
                .map(|s| serde_json::from_str(&s))
                .transpose()
                .map_err(StorageError::from)?,
            started_at: parse_ts(r.get("started_at"))?,
            finished_at: opt_ts(r.get("finished_at"))?,
        });
    }
    Ok(capped(out, MAX_EXECUTIONS))
}

async fn approvals(pool: &SqlitePool, run: &str) -> Result<Capped<ApprovalRecord>, ReportError> {
    let rows = sqlx::query(APPROVALS_SQL)
        .bind(run)
        .bind(MAX_APPROVALS + 1)
        .fetch_all(pool)
        .await
        .map_err(StorageError::from)?;
    let mut out = Vec::with_capacity(rows.len());
    for r in &rows {
        out.push(ApprovalRecord {
            id: r.get("id"),
            tool: r.get("tool"),
            summary: r.get("summary"),
            risk: r.get("risk"),
            status: r.get("status"),
            decided_by: r.get("decided_by"),
            decision_note: r.get("decision_note"),
            outcome: r.get("outcome"),
            requested_at: parse_ts(r.get("created_at"))?,
            decided_at: opt_ts(r.get("decided_at"))?,
        });
    }
    Ok(capped(out, MAX_APPROVALS))
}

async fn handovers(pool: &SqlitePool, run: &str) -> Result<Capped<HandoverReport>, ReportError> {
    let rows: Vec<(String,)> = sqlx::query_as(HANDOVERS_SQL)
        .bind(run)
        .bind(MAX_HANDOVERS + 1)
        .fetch_all(pool)
        .await
        .map_err(StorageError::from)?;
    let out = rows
        .into_iter()
        .map(|(r,)| serde_json::from_str(&r))
        .collect::<Result<Vec<HandoverReport>, _>>()
        .map_err(StorageError::from)?;
    Ok(capped(out, MAX_HANDOVERS))
}

/// The employee's latest non-empty text among the last few messages.
async fn last_assistant_text(pool: &SqlitePool, run: &str) -> Result<Option<String>, ReportError> {
    let rows: Vec<(String,)> = sqlx::query_as(TAIL_MESSAGES_SQL)
        .bind(run)
        .bind(MAX_TAIL_MESSAGES)
        .fetch_all(pool)
        .await
        .map_err(StorageError::from)?;
    for (raw,) in rows {
        let m: Message = serde_json::from_str(&raw).map_err(StorageError::from)?;
        if m.role != Role::Assistant {
            continue;
        }
        let text = m.text();
        if !text.trim().is_empty() {
            return Ok(Some(text));
        }
    }
    Ok(None)
}

struct Window {
    employee: String,
    task: Option<String>,
    from: String,
    to: String,
}

async fn usage_totals(pool: &SqlitePool, w: &Window) -> Result<UsageTotals, ReportError> {
    let r = sqlx::query(USAGE_TOTALS_SQL)
        .bind(&w.employee)
        .bind(w.task.as_deref())
        .bind(&w.from)
        .bind(&w.to)
        .fetch_one(pool)
        .await
        .map_err(StorageError::from)?;
    Ok(UsageTotals {
        totals: RequestTotals {
            requests: r.get("requests"),
            failed: r.get("failed"),
            input_tokens: r.get("input_tokens"),
            output_tokens: r.get("output_tokens"),
        },
        priced: r.get("priced"),
        known_usd: r.get("known_usd"),
    })
}

async fn models_seen(pool: &SqlitePool, w: &Window) -> Result<Capped<ModelUsage>, ReportError> {
    let rows = sqlx::query(MODELS_SEEN_SQL)
        .bind(&w.employee)
        .bind(w.task.as_deref())
        .bind(&w.from)
        .bind(&w.to)
        .bind(MAX_MODELS + 1)
        .fetch_all(pool)
        .await
        .map_err(StorageError::from)?;
    let out = rows
        .iter()
        .map(|r| ModelUsage {
            model: ModelLabel {
                provider: r.get("provider"),
                model_id: r.get("model_id"),
                account_id: r.get("account_id"),
            },
            requests: r.get("requests"),
            failed_requests: r.get("failed"),
        })
        .collect();
    Ok(capped(out, MAX_MODELS))
}
