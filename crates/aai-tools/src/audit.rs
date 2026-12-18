//! Durable audit trail of tool invocations.
//!
//! One row per attempt, including calls refused before running. Arguments are
//! recorded as a digest and a short summary only.

use crate::approval::{ApprovalId, enum_parse, enum_str, parse_id};
use crate::descriptor::Effect;
use crate::error::ToolError;
use crate::output::InvocationId;
use aai_core::RiskLevel;
use aai_core::id::{CompanyId, EmployeeId, RunId, TaskId};
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

/// What the gatekeeper decided about the call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditDecision {
    /// Allowed by policy without a human.
    Allowed,
    /// Ran on the strength of a human approval.
    Approved,
    /// Held for approval; did not run.
    ApprovalRequired,
    DeniedPermission,
    /// Emergency stop, command deny list or another code-level policy.
    DeniedPolicy,
    /// An approved request could not be used (wrong state, employee or workspace).
    DeniedApproval,
    InvalidArguments,
    UnknownTool,
}

/// What actually happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditOutcome {
    /// Execution began and no completion was recorded (crash or audit failure).
    Started,
    Success,
    Error,
    Timeout,
    Cancelled,
    PendingApproval,
    NotRun,
}

impl AuditOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Started => "started",
            Self::Success => "success",
            Self::Error => "error",
            Self::Timeout => "timeout",
            Self::Cancelled => "cancelled",
            Self::PendingApproval => "pending_approval",
            Self::NotRun => "not_run",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AuditRecord {
    pub id: InvocationId,
    pub at: DateTime<Utc>,
    pub run_id: RunId,
    pub employee_id: EmployeeId,
    pub task_id: Option<TaskId>,
    pub company_id: Option<CompanyId>,
    pub tool: String,
    pub tool_version: Option<String>,
    pub args_digest: String,
    pub summary: String,
    pub risk: Option<RiskLevel>,
    pub effect: Option<Effect>,
    pub decision: AuditDecision,
    pub outcome: AuditOutcome,
    pub error_code: Option<String>,
    pub error: Option<String>,
    pub approval_id: Option<ApprovalId>,
    /// The standing or run grant that let the call run without a person.
    pub grant_id: Option<String>,
    pub files_modified: Vec<String>,
    pub output_bytes: u64,
    pub truncated: bool,
    pub duration_ms: u64,
}

/// Repository over the `tool_audit` table.
#[derive(Clone)]
pub struct AuditLog {
    pool: SqlitePool,
}

const COLS: &str = "id, at, run_id, employee_id, task_id, company_id, tool, tool_version, args_digest, summary, risk, effect, decision, \
                    outcome, error_code, error, approval_id, grant_id, files_modified, output_bytes, truncated, duration_ms";

impl AuditLog {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub(crate) async fn insert(&self, r: &AuditRecord) -> Result<(), ToolError> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO tool_audit ({COLS}) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)"
        )))
        .bind(r.id.to_string())
        .bind(ts(r.at))
        .bind(r.run_id.to_string())
        .bind(r.employee_id.to_string())
        .bind(r.task_id.map(|t| t.to_string()))
        .bind(r.company_id.map(|c| c.to_string()))
        .bind(&r.tool)
        .bind(&r.tool_version)
        .bind(&r.args_digest)
        .bind(&r.summary)
        .bind(r.risk.map(|v| enum_str(&v)).transpose()?)
        .bind(r.effect.map(|v| enum_str(&v)).transpose()?)
        .bind(enum_str(&r.decision)?)
        .bind(enum_str(&r.outcome)?)
        .bind(&r.error_code)
        .bind(&r.error)
        .bind(r.approval_id.map(|a| a.to_string()))
        .bind(&r.grant_id)
        .bind(serde_json::to_string(&r.files_modified)?)
        .bind(to_i64(r.output_bytes))
        .bind(r.truncated)
        .bind(to_i64(r.duration_ms))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Record how a previously inserted `started` row ended.
    pub(crate) async fn finish(&self, r: &AuditRecord) -> Result<(), ToolError> {
        sqlx::query(
            "UPDATE tool_audit SET outcome=?, error_code=?, error=?, files_modified=?, output_bytes=?, truncated=?, duration_ms=? WHERE id=?",
        )
        .bind(enum_str(&r.outcome)?)
        .bind(&r.error_code)
        .bind(&r.error)
        .bind(serde_json::to_string(&r.files_modified)?)
        .bind(to_i64(r.output_bytes))
        .bind(r.truncated)
        .bind(to_i64(r.duration_ms))
        .bind(r.id.to_string())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn get(&self, id: InvocationId) -> Result<Option<AuditRecord>, ToolError> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM tool_audit WHERE id=?"
        )))
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| from_row(&r)).transpose()?)
    }

    /// All invocations of one run, oldest first.
    pub async fn for_run(&self, run_id: RunId) -> Result<Vec<AuditRecord>, ToolError> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM tool_audit WHERE run_id=? ORDER BY at, id"
        )))
        .bind(run_id.to_string())
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(from_row).collect::<Result<Vec<_>, _>>()?)
    }

    /// Most recent invocations of one employee, newest first.
    pub async fn for_employee(
        &self,
        employee_id: EmployeeId,
        limit: i64,
    ) -> Result<Vec<AuditRecord>, ToolError> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM tool_audit WHERE employee_id=? ORDER BY at DESC, id DESC LIMIT ?"
        )))
        .bind(employee_id.to_string())
        .bind(limit.clamp(1, 1000))
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(from_row).collect::<Result<Vec<_>, _>>()?)
    }

    /// Most recent invocations across everything, newest first.
    pub async fn recent(&self, limit: i64) -> Result<Vec<AuditRecord>, ToolError> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM tool_audit ORDER BY at DESC, id DESC LIMIT ?"
        )))
        .bind(limit.clamp(1, 1000))
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(from_row).collect::<Result<Vec<_>, _>>()?)
    }
}

fn to_i64(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

fn to_u64(v: i64) -> u64 {
    u64::try_from(v).unwrap_or(0)
}

fn from_row(r: &sqlx::sqlite::SqliteRow) -> Result<AuditRecord, StorageError> {
    Ok(AuditRecord {
        id: InvocationId(parse_id("invocation id", r.get("id"))?),
        at: parse_ts(r.get("at"))?,
        run_id: parse_id("run id", r.get("run_id"))?,
        employee_id: parse_id("employee id", r.get("employee_id"))?,
        task_id: r
            .get::<Option<String>, _>("task_id")
            .map(|s| parse_id("task id", &s))
            .transpose()?,
        company_id: r
            .get::<Option<String>, _>("company_id")
            .map(|s| parse_id("company id", &s))
            .transpose()?,
        tool: r.get("tool"),
        tool_version: r.get("tool_version"),
        args_digest: r.get("args_digest"),
        summary: r.get("summary"),
        risk: r
            .get::<Option<String>, _>("risk")
            .map(enum_parse)
            .transpose()?,
        effect: r
            .get::<Option<String>, _>("effect")
            .map(enum_parse)
            .transpose()?,
        decision: enum_parse(r.get("decision"))?,
        outcome: enum_parse(r.get("outcome"))?,
        error_code: r.get("error_code"),
        error: r.get("error"),
        approval_id: r
            .get::<Option<String>, _>("approval_id")
            .map(|s| parse_id("approval id", &s))
            .transpose()?,
        grant_id: r.get("grant_id"),
        files_modified: serde_json::from_str(r.get("files_modified"))?,
        output_bytes: to_u64(r.get("output_bytes")),
        truncated: r.get("truncated"),
        duration_ms: to_u64(r.get("duration_ms")),
    })
}
