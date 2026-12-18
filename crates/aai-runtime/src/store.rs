//! Persistence for runs, transcripts, tool execution records and handovers.

use crate::RuntimeError;
use crate::handover::HandoverReport;
use crate::state::{Run, RunState};
use crate::status::AgentStatus;
use aai_core::id::{EmployeeId, RunId, TaskId};
use aai_gateway::Message;
use aai_storage::{Db, StorageError, parse_ts, ts};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionStatus {
    /// Recorded before the tool ran. If found later without a result, the outcome is unknown.
    Started,
    Succeeded,
    Failed,
    /// Was `Started` when the process stopped. Must be verified before any retry.
    Uncertain,
    /// Nothing ran: the call is held for a person's decision. `result` holds
    /// the tool layer's hold notice, whose `held_for_approval` names the
    /// approval. Becomes `Succeeded` or `Failed` once decided.
    AwaitingApproval,
    /// Started, then cancelled by a person (emergency stop or stopping the
    /// run) before it finished. It may have partly taken effect; it is not
    /// run again by the engine.
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolExecution {
    pub run_id: RunId,
    pub call_id: String,
    pub tool: String,
    pub arguments: serde_json::Value,
    pub effect: crate::tools::ToolEffect,
    pub status: ExecutionStatus,
    pub result: Option<crate::tools::ToolOutput>,
    pub started_at: chrono::DateTime<chrono::Utc>,
    pub finished_at: Option<chrono::DateTime<chrono::Utc>>,
}

#[derive(Clone)]
pub struct RunStore {
    pool: SqlitePool,
}

fn enum_str<T: Serialize>(v: &T) -> Result<String, RuntimeError> {
    Ok(serde_json::to_value(v)?
        .as_str()
        .unwrap_or_default()
        .to_string())
}

fn enum_parse<T: serde::de::DeserializeOwned>(s: String) -> Result<T, RuntimeError> {
    Ok(serde_json::from_value(serde_json::Value::String(s))?)
}

fn corrupt(what: &str, v: &str) -> RuntimeError {
    RuntimeError::Storage(StorageError::Corrupt(format!("{what} {v}")))
}

const RUN_COLS: &str = "id, employee_id, company_id, task_id, status, objective, state, created_at, updated_at, finished_at";

impl RunStore {
    pub fn new(db: &Db) -> Self {
        Self {
            pool: db.pool().clone(),
        }
    }

    // ---- runs -----------------------------------------------------------

    pub async fn insert(&self, r: &Run) -> Result<(), RuntimeError> {
        sqlx::query(
            "INSERT INTO agent_runs (id, employee_id, company_id, task_id, status, objective, state, created_at, updated_at, finished_at)
             VALUES (?,?,?,?,?,?,?,?,?,?)",
        )
        .bind(r.id.to_string())
        .bind(r.employee_id.to_string())
        .bind(r.company_id.map(|c| c.to_string()))
        .bind(r.task_id.map(|t| t.to_string()))
        .bind(enum_str(&r.status)?)
        .bind(&r.objective)
        .bind(serde_json::to_string(&r.state)?)
        .bind(ts(r.created_at))
        .bind(ts(r.updated_at))
        .bind(r.finished_at.map(ts))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Persist status and state. Called after every step: this is the checkpoint.
    pub async fn save(&self, r: &mut Run) -> Result<(), RuntimeError> {
        r.updated_at = aai_core::now();
        if r.status.is_terminal() && r.finished_at.is_none() {
            r.finished_at = Some(r.updated_at);
        }
        let n = sqlx::query(
            "UPDATE agent_runs SET status=?, state=?, updated_at=?, finished_at=? WHERE id=?",
        )
        .bind(enum_str(&r.status)?)
        .bind(serde_json::to_string(&r.state)?)
        .bind(ts(r.updated_at))
        .bind(r.finished_at.map(ts))
        .bind(r.id.to_string())
        .execute(&self.pool)
        .await?
        .rows_affected();
        if n == 0 {
            return Err(RuntimeError::RunNotFound(r.id));
        }
        Ok(())
    }

    pub async fn get(&self, id: RunId) -> Result<Run, RuntimeError> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {RUN_COLS} FROM agent_runs WHERE id=?"
        )))
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?
        .ok_or(RuntimeError::RunNotFound(id))?;
        run_from(&row)
    }

    /// Runs in any of `statuses`, oldest first. Filtered in SQL.
    pub async fn list_by_statuses(
        &self,
        statuses: &[AgentStatus],
    ) -> Result<Vec<Run>, RuntimeError> {
        if statuses.is_empty() {
            return Ok(Vec::new());
        }
        // Only `?` placeholders are formatted in; every value is bound.
        let placeholders = vec!["?"; statuses.len()].join(",");
        let sql = format!(
            "SELECT {RUN_COLS} FROM agent_runs WHERE status IN ({placeholders}) ORDER BY created_at"
        );
        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql));
        for s in statuses {
            q = q.bind(enum_str(s)?);
        }
        let rows = q.fetch_all(&self.pool).await?;
        rows.iter().map(run_from).collect()
    }

    pub async fn list_for_employee(
        &self,
        employee: EmployeeId,
        limit: i64,
    ) -> Result<Vec<Run>, RuntimeError> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {RUN_COLS} FROM agent_runs WHERE employee_id=? ORDER BY created_at DESC LIMIT ?"
        )))
        .bind(employee.to_string())
        .bind(limit.clamp(1, 500))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(run_from).collect()
    }

    pub async fn list_for_task(&self, task: TaskId) -> Result<Vec<Run>, RuntimeError> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {RUN_COLS} FROM agent_runs WHERE task_id=? ORDER BY created_at"
        )))
        .bind(task.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(run_from).collect()
    }

    /// Most recent runs, newest first.
    pub async fn recent(&self, limit: i64) -> Result<Vec<Run>, RuntimeError> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {RUN_COLS} FROM agent_runs ORDER BY updated_at DESC LIMIT ?"
        )))
        .bind(limit.clamp(1, 500))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(run_from).collect()
    }

    // ---- transcript -----------------------------------------------------

    pub async fn append_message(&self, run: RunId, m: &Message) -> Result<i64, RuntimeError> {
        let (seq,): (i64,) = sqlx::query_as(
            "INSERT INTO run_messages (run_id, seq, message, at)
             VALUES (?1, (SELECT COALESCE(MAX(seq), -1) + 1 FROM run_messages WHERE run_id = ?1), ?2, ?3) RETURNING seq",
        )
        .bind(run.to_string())
        .bind(serde_json::to_string(m)?)
        .bind(ts(aai_core::now()))
        .fetch_one(&self.pool)
        .await?;
        Ok(seq)
    }

    pub async fn messages(&self, run: RunId) -> Result<Vec<Message>, RuntimeError> {
        let rows: Vec<(String,)> =
            sqlx::query_as("SELECT message FROM run_messages WHERE run_id=? ORDER BY seq")
                .bind(run.to_string())
                .fetch_all(&self.pool)
                .await?;
        rows.into_iter()
            .map(|(m,)| Ok(serde_json::from_str(&m)?))
            .collect()
    }

    pub async fn message_count(&self, run: RunId) -> Result<i64, RuntimeError> {
        let (n,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM run_messages WHERE run_id=?")
            .bind(run.to_string())
            .fetch_one(&self.pool)
            .await?;
        Ok(n)
    }

    // ---- tool executions ------------------------------------------------

    /// Record that a call is about to run. Returns the existing record instead
    /// if this call id was already recorded for the run.
    pub async fn begin_execution(
        &self,
        e: &ToolExecution,
    ) -> Result<Option<ToolExecution>, RuntimeError> {
        let inserted = sqlx::query(
            "INSERT INTO tool_executions (run_id, call_id, tool, arguments, effect, status, started_at)
             VALUES (?,?,?,?,?,?,?) ON CONFLICT(run_id, call_id) DO NOTHING",
        )
        .bind(e.run_id.to_string())
        .bind(&e.call_id)
        .bind(&e.tool)
        .bind(e.arguments.to_string())
        .bind(enum_str(&e.effect)?)
        .bind(enum_str(&ExecutionStatus::Started)?)
        .bind(ts(e.started_at))
        .execute(&self.pool)
        .await?
        .rows_affected();
        if inserted == 1 {
            Ok(None)
        } else {
            self.execution(e.run_id, &e.call_id).await
        }
    }

    pub async fn finish_execution(
        &self,
        run: RunId,
        call_id: &str,
        status: ExecutionStatus,
        out: Option<&crate::tools::ToolOutput>,
    ) -> Result<(), RuntimeError> {
        sqlx::query("UPDATE tool_executions SET status=?, result=?, finished_at=? WHERE run_id=? AND call_id=?")
            .bind(enum_str(&status)?)
            .bind(out.map(serde_json::to_string).transpose()?)
            .bind(ts(aai_core::now()))
            .bind(run.to_string())
            .bind(call_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn execution(
        &self,
        run: RunId,
        call_id: &str,
    ) -> Result<Option<ToolExecution>, RuntimeError> {
        let row = sqlx::query("SELECT * FROM tool_executions WHERE run_id=? AND call_id=?")
            .bind(run.to_string())
            .bind(call_id)
            .fetch_optional(&self.pool)
            .await?;
        row.as_ref().map(exec_from).transpose()
    }

    pub async fn executions(&self, run: RunId) -> Result<Vec<ToolExecution>, RuntimeError> {
        let rows = sqlx::query(
            "SELECT * FROM tool_executions WHERE run_id=? ORDER BY started_at, call_id",
        )
        .bind(run.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(exec_from).collect()
    }

    /// Mark a call that has just returned "held for approval". Only a call
    /// still `Started` (or `Uncertain`, for a repeated read) is changed;
    /// returns whether it was.
    pub async fn hold_execution(
        &self,
        run: RunId,
        call_id: &str,
        out: &crate::tools::ToolOutput,
    ) -> Result<bool, RuntimeError> {
        let n = sqlx::query("UPDATE tool_executions SET status=?, result=? WHERE run_id=? AND call_id=? AND status IN (?,?)")
            .bind(enum_str(&ExecutionStatus::AwaitingApproval)?)
            .bind(serde_json::to_string(out)?)
            .bind(run.to_string())
            .bind(call_id)
            .bind(enum_str(&ExecutionStatus::Started)?)
            .bind(enum_str(&ExecutionStatus::Uncertain)?)
            .execute(&self.pool)
            .await?
            .rows_affected();
        Ok(n == 1)
    }

    /// The run's call held for approval `approval_id`, if it is still held.
    pub async fn held_execution(
        &self,
        run: RunId,
        approval_id: &str,
    ) -> Result<Option<ToolExecution>, RuntimeError> {
        let row = sqlx::query("SELECT * FROM tool_executions WHERE run_id=? AND status=? AND json_extract(result, '$.held_for_approval')=?")
            .bind(run.to_string())
            .bind(enum_str(&ExecutionStatus::AwaitingApproval)?)
            .bind(approval_id)
            .fetch_optional(&self.pool)
            .await?;
        row.as_ref().map(exec_from).transpose()
    }

    /// Record the decided outcome of a held call. Only a call still
    /// `AwaitingApproval` is changed, so a decision is applied at most once;
    /// returns whether it was applied.
    pub async fn resolve_held_execution(
        &self,
        run: RunId,
        call_id: &str,
        status: ExecutionStatus,
        out: &crate::tools::ToolOutput,
    ) -> Result<bool, RuntimeError> {
        let n = sqlx::query("UPDATE tool_executions SET status=?, result=?, finished_at=? WHERE run_id=? AND call_id=? AND status=?")
            .bind(enum_str(&status)?)
            .bind(serde_json::to_string(out)?)
            .bind(ts(aai_core::now()))
            .bind(run.to_string())
            .bind(call_id)
            .bind(enum_str(&ExecutionStatus::AwaitingApproval)?)
            .execute(&self.pool)
            .await?
            .rows_affected();
        Ok(n == 1)
    }

    /// Calls that were started but never finished become `Uncertain`.
    /// Returns how many were found.
    pub async fn mark_started_uncertain(&self, run: RunId) -> Result<u64, RuntimeError> {
        Ok(sqlx::query(
            "UPDATE tool_executions SET status='uncertain' WHERE run_id=? AND status='started'",
        )
        .bind(run.to_string())
        .execute(&self.pool)
        .await?
        .rows_affected())
    }

    // ---- handovers ------------------------------------------------------

    pub async fn save_handover(&self, h: &HandoverReport) -> Result<(), RuntimeError> {
        sqlx::query("INSERT INTO handovers (id, run_id, employee_id, task_id, reason, report, at) VALUES (?,?,?,?,?,?,?)")
            .bind(aai_core::id::EventId::new().to_string())
            .bind(h.run_id.to_string())
            .bind(h.agent_id.to_string())
            .bind(h.task_id.map(|t| t.to_string()))
            .bind(h.reason.summary())
            .bind(serde_json::to_string(h)?)
            .bind(ts(h.at))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn handovers(&self, run: RunId) -> Result<Vec<HandoverReport>, RuntimeError> {
        let rows: Vec<(String,)> =
            sqlx::query_as("SELECT report FROM handovers WHERE run_id=? ORDER BY at, id")
                .bind(run.to_string())
                .fetch_all(&self.pool)
                .await?;
        rows.into_iter()
            .map(|(r,)| Ok(serde_json::from_str(&r)?))
            .collect()
    }

    pub async fn handovers_for_employee(
        &self,
        employee: EmployeeId,
        limit: i64,
    ) -> Result<Vec<HandoverReport>, RuntimeError> {
        let rows: Vec<(String,)> = sqlx::query_as(
            "SELECT report FROM handovers WHERE employee_id=? ORDER BY at DESC, id DESC LIMIT ?",
        )
        .bind(employee.to_string())
        .bind(limit.clamp(1, 200))
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter()
            .map(|(r,)| Ok(serde_json::from_str(&r)?))
            .collect()
    }
}

fn run_from(r: &sqlx::sqlite::SqliteRow) -> Result<Run, RuntimeError> {
    let id: String = r.get("id");
    let emp: String = r.get("employee_id");
    let opt_id = |col: &str| -> Option<String> { r.get(col) };
    let state: RunState = serde_json::from_str(r.get("state"))?;
    Ok(Run {
        id: id.parse().map_err(|_| corrupt("run id", &id))?,
        employee_id: emp.parse().map_err(|_| corrupt("employee id", &emp))?,
        company_id: opt_id("company_id")
            .map(|s| s.parse().map_err(|_| corrupt("company id", &s)))
            .transpose()?,
        task_id: opt_id("task_id")
            .map(|s| s.parse().map_err(|_| corrupt("task id", &s)))
            .transpose()?,
        status: enum_parse(r.get("status"))?,
        objective: r.get("objective"),
        state,
        created_at: parse_ts(r.get("created_at"))?,
        updated_at: parse_ts(r.get("updated_at"))?,
        finished_at: r
            .get::<Option<String>, _>("finished_at")
            .map(|s| parse_ts(&s))
            .transpose()?,
    })
}

fn exec_from(r: &sqlx::sqlite::SqliteRow) -> Result<ToolExecution, RuntimeError> {
    let run: String = r.get("run_id");
    Ok(ToolExecution {
        run_id: run.parse().map_err(|_| corrupt("run id", &run))?,
        call_id: r.get("call_id"),
        tool: r.get("tool"),
        arguments: serde_json::from_str(r.get("arguments"))?,
        effect: enum_parse(r.get("effect"))?,
        status: enum_parse(r.get("status"))?,
        result: r
            .get::<Option<String>, _>("result")
            .map(|s| serde_json::from_str(&s))
            .transpose()?,
        started_at: parse_ts(r.get("started_at"))?,
        finished_at: r
            .get::<Option<String>, _>("finished_at")
            .map(|s| parse_ts(&s))
            .transpose()?,
    })
}
