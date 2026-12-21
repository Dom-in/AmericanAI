//! SQLite persistence for servers, tool reviews, launch approvals and the audit trail.

use crate::config::{McpServer, McpServerId};
use crate::error::{McpError, McpResult};
use crate::policy::{ApprovalState, ToolPolicy};
use crate::protocol::types::{Implementation, ToolDefinition};
use crate::protocol::version::Era;
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

mod audit;
mod rows;
mod sign_in;
mod tools;
use rows::*;
pub(crate) use sign_in::SignInRecord;

fn enum_str<T: Serialize>(value: &T) -> Result<String, StorageError> {
    match serde_json::to_value(value)? {
        Value::String(s) => Ok(s),
        other => Err(StorageError::Corrupt(format!(
            "expected a string enum, got {other}"
        ))),
    }
}

fn enum_parse<T: DeserializeOwned>(text: String) -> Result<T, StorageError> {
    Ok(serde_json::from_value(Value::String(text))?)
}

fn opt_ts(value: Option<String>) -> Result<Option<DateTime<Utc>>, StorageError> {
    value.as_deref().map(parse_ts).transpose()
}

fn opt_json(value: Option<String>) -> Result<Option<Value>, StorageError> {
    Ok(value.as_deref().map(serde_json::from_str).transpose()?)
}

/// The user's recorded approval to launch a local server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchApproval {
    pub spec_hash: String,
    pub approved_by: String,
    pub approved_at: DateTime<Utc>,
}

/// A tool as known to the application: the server's definition plus the user's decisions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredTool {
    pub server_id: McpServerId,
    /// The server's own name for the tool.
    pub name: String,
    /// `mcp.<slug>.<tool>`.
    pub exposed_name: String,
    pub title: Option<String>,
    /// Raw, untrusted.
    pub description: String,
    pub input_schema: Value,
    pub output_schema: Option<Value>,
    pub annotations: Option<Value>,
    pub definition_hash: String,
    pub approved_hash: Option<String>,
    /// The definition as it was when approved, for showing what changed.
    pub approved_definition: Option<Value>,
    pub approved_by: Option<String>,
    pub approved_at: Option<DateTime<Utc>>,
    pub policy: ToolPolicy,
    /// Still advertised by the server.
    pub present: bool,
    pub first_seen_at: DateTime<Utc>,
    pub last_seen_at: DateTime<Utc>,
    pub changed_at: Option<DateTime<Utc>>,
}

impl StoredTool {
    pub fn approval_state(&self) -> ApprovalState {
        match &self.approved_hash {
            None => ApprovalState::PendingReview,
            // `changed_at` stays set until the user approves again, so a server
            // cannot change a tool and quietly change it back.
            Some(hash) if *hash == self.definition_hash && self.changed_at.is_none() => {
                ApprovalState::Approved
            }
            Some(_) => ApprovalState::DefinitionChanged,
        }
    }

    pub fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: self.name.clone(),
            title: self.title.clone(),
            description: self.description.clone(),
            input_schema: self.input_schema.clone(),
            output_schema: self.output_schema.clone(),
            annotations: self.annotations.clone(),
        }
    }
}

/// How a call ended, for the audit trail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CallOutcome {
    Ok,
    /// The tool ran and reported an error (`isError`).
    ToolError,
    /// Refused before reaching the server (policy, scope, approval).
    Denied,
    Timeout,
    Cancelled,
    /// Transport or protocol failure.
    Failed,
}

/// One attempted tool call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct McpCallRecord {
    pub id: Uuid,
    pub server_id: McpServerId,
    pub tool: String,
    pub exposed_name: String,
    pub company_id: Option<String>,
    pub employee_id: Option<String>,
    pub task_ref: Option<String>,
    /// SHA-256 of the canonical arguments; the arguments themselves are not stored.
    pub args_digest: String,
    pub approved_by: Option<String>,
    pub outcome: CallOutcome,
    pub error: Option<String>,
    pub duration_ms: u64,
    pub result_bytes: u64,
    pub truncated: bool,
    pub at: DateTime<Utc>,
}

/// A security-relevant happening.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct McpLogEntry {
    pub id: Uuid,
    pub server_id: McpServerId,
    /// e.g. `tool_definition_changed`, `launch_approved`, `server_crashed`.
    pub kind: String,
    pub summary: String,
    pub detail: Value,
    pub at: DateTime<Utc>,
}

/// Connection facts remembered between runs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ConnectionMemo {
    pub era_hint: Option<Era>,
    pub protocol_version: Option<String>,
    pub server_info: Option<Implementation>,
}

#[derive(Clone)]
pub struct McpStore {
    pool: SqlitePool,
}

const SERVER_COLS: &str = "id, name, slug, transport, enabled, scope, trust, tool_defaults, this_pc_only, created_at, updated_at, last_connected_at, last_error, last_error_at";
const TOOL_COLS: &str = "server_id, name, exposed_name, title, description, input_schema, output_schema, annotations, definition_hash, approved_hash, \
     approved_definition, approved_by, approved_at, enabled, risk, side_effect, requires_approval, present, first_seen_at, last_seen_at, changed_at";
const CALL_COLS: &str = "id, server_id, tool, exposed_name, company_id, employee_id, task_ref, args_digest, approved_by, outcome, error, duration_ms, result_bytes, truncated, at";

impl McpStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    // --- servers ---------------------------------------------------------

    pub async fn insert_server(&self, s: &McpServer) -> McpResult<()> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO mcp_servers ({SERVER_COLS}) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?)"
        )))
        .bind(s.id.to_string())
        .bind(&s.name)
        .bind(&s.slug)
        .bind(serde_json::to_string(&s.transport).map_err(StorageError::from)?)
        .bind(s.enabled)
        .bind(serde_json::to_string(&s.scope).map_err(StorageError::from)?)
        .bind(enum_str(&s.trust)?)
        .bind(serde_json::to_string(&s.tool_defaults).map_err(StorageError::from)?)
        .bind(s.this_pc_only)
        .bind(ts(s.created_at))
        .bind(ts(s.updated_at))
        .bind(s.last_connected_at.map(ts))
        .bind(&s.last_error)
        .bind(s.last_error_at.map(ts))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Persist the user-editable fields of a server.
    pub async fn update_server(&self, s: &McpServer) -> McpResult<()> {
        sqlx::query("UPDATE mcp_servers SET name=?, transport=?, enabled=?, scope=?, trust=?, tool_defaults=?, this_pc_only=?, updated_at=? WHERE id=?")
            .bind(&s.name)
            .bind(serde_json::to_string(&s.transport).map_err(StorageError::from)?)
            .bind(s.enabled)
            .bind(serde_json::to_string(&s.scope).map_err(StorageError::from)?)
            .bind(enum_str(&s.trust)?)
            .bind(serde_json::to_string(&s.tool_defaults).map_err(StorageError::from)?)
            .bind(s.this_pc_only)
            .bind(ts(s.updated_at))
            .bind(s.id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn delete_server(&self, id: McpServerId) -> McpResult<bool> {
        let done = sqlx::query("DELETE FROM mcp_servers WHERE id=?")
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }

    pub async fn get_server(&self, id: McpServerId) -> McpResult<Option<McpServer>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {SERVER_COLS} FROM mcp_servers WHERE id=?"
        )))
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.as_ref().map(server_from_row).transpose()?)
    }

    pub async fn list_servers(&self) -> McpResult<Vec<McpServer>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {SERVER_COLS} FROM mcp_servers ORDER BY created_at, id"
        )))
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(server_from_row).collect::<Result<_, _>>()?)
    }

    pub async fn record_connected(
        &self,
        id: McpServerId,
        era: Era,
        version: &str,
        server_info: Option<&Implementation>,
    ) -> McpResult<()> {
        sqlx::query("UPDATE mcp_servers SET last_connected_at=?, era_hint=?, protocol_version=?, server_info=?, last_error=NULL, last_error_at=NULL WHERE id=?")
            .bind(ts(aai_core::now()))
            .bind(enum_str(&era)?)
            .bind(version)
            .bind(server_info.map(serde_json::to_string).transpose().map_err(StorageError::from)?)
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn record_error(&self, id: McpServerId, error: &str) -> McpResult<()> {
        sqlx::query("UPDATE mcp_servers SET last_error=?, last_error_at=? WHERE id=?")
            .bind(error)
            .bind(ts(aai_core::now()))
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Forget what was learned about the server's protocol (its launch spec or URL changed).
    pub async fn clear_memo(&self, id: McpServerId) -> McpResult<()> {
        sqlx::query("UPDATE mcp_servers SET era_hint=NULL, protocol_version=NULL, server_info=NULL WHERE id=?").bind(id.to_string()).execute(&self.pool).await?;
        Ok(())
    }

    pub async fn memo(&self, id: McpServerId) -> McpResult<ConnectionMemo> {
        let row = sqlx::query(
            "SELECT era_hint, protocol_version, server_info FROM mcp_servers WHERE id=?",
        )
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Ok(ConnectionMemo::default());
        };
        let era: Option<String> = row.get("era_hint");
        let info: Option<String> = row.get("server_info");
        Ok(ConnectionMemo {
            era_hint: era.map(enum_parse).transpose()?,
            protocol_version: row.get("protocol_version"),
            server_info: info
                .as_deref()
                .map(serde_json::from_str)
                .transpose()
                .map_err(StorageError::from)?,
        })
    }

    // --- launch approvals --------------------------------------------------

    pub async fn launch_approval(&self, id: McpServerId) -> McpResult<Option<LaunchApproval>> {
        let row = sqlx::query("SELECT spec_hash, approved_by, approved_at FROM mcp_launch_approvals WHERE server_id=?").bind(id.to_string()).fetch_optional(&self.pool).await?;
        match row {
            Some(r) => Ok(Some(LaunchApproval {
                spec_hash: r.get("spec_hash"),
                approved_by: r.get("approved_by"),
                approved_at: parse_ts(r.get("approved_at"))?,
            })),
            None => Ok(None),
        }
    }

    pub async fn set_launch_approval(
        &self,
        id: McpServerId,
        approval: &LaunchApproval,
    ) -> McpResult<()> {
        sqlx::query(
            "INSERT INTO mcp_launch_approvals (server_id, spec_hash, approved_by, approved_at) VALUES (?,?,?,?)
             ON CONFLICT(server_id) DO UPDATE SET spec_hash=excluded.spec_hash, approved_by=excluded.approved_by, approved_at=excluded.approved_at",
        )
        .bind(id.to_string())
        .bind(&approval.spec_hash)
        .bind(&approval.approved_by)
        .bind(ts(approval.approved_at))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn clear_launch_approval(&self, id: McpServerId) -> McpResult<()> {
        sqlx::query("DELETE FROM mcp_launch_approvals WHERE server_id=?")
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}
