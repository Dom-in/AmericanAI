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

const SERVER_COLS: &str = "id, name, slug, transport, enabled, scope, trust, tool_defaults, created_at, updated_at, last_connected_at, last_error, last_error_at";
const TOOL_COLS: &str = "server_id, name, exposed_name, title, description, input_schema, output_schema, annotations, definition_hash, approved_hash, \
     approved_definition, approved_by, approved_at, enabled, risk, side_effect, requires_approval, present, first_seen_at, last_seen_at, changed_at";
const CALL_COLS: &str = "id, server_id, tool, exposed_name, company_id, employee_id, task_ref, args_digest, approved_by, outcome, error, duration_ms, result_bytes, truncated, at";

fn server_from_row(r: &SqliteRow) -> Result<McpServer, StorageError> {
    let id: String = r.get("id");
    Ok(McpServer {
        id: id
            .parse()
            .map_err(|_| StorageError::Corrupt(format!("mcp server id {id}")))?,
        name: r.get("name"),
        slug: r.get("slug"),
        transport: serde_json::from_str(r.get("transport"))?,
        enabled: r.get("enabled"),
        scope: serde_json::from_str(r.get("scope"))?,
        trust: enum_parse(r.get("trust"))?,
        tool_defaults: serde_json::from_str(r.get("tool_defaults"))?,
        created_at: parse_ts(r.get("created_at"))?,
        updated_at: parse_ts(r.get("updated_at"))?,
        last_connected_at: opt_ts(r.get("last_connected_at"))?,
        last_error: r.get("last_error"),
        last_error_at: opt_ts(r.get("last_error_at"))?,
    })
}

fn tool_from_row(r: &SqliteRow) -> Result<StoredTool, StorageError> {
    let server_id: String = r.get("server_id");
    Ok(StoredTool {
        server_id: server_id
            .parse()
            .map_err(|_| StorageError::Corrupt(format!("mcp server id {server_id}")))?,
        name: r.get("name"),
        exposed_name: r.get("exposed_name"),
        title: r.get("title"),
        description: r.get("description"),
        input_schema: serde_json::from_str(r.get("input_schema"))?,
        output_schema: opt_json(r.get("output_schema"))?,
        annotations: opt_json(r.get("annotations"))?,
        definition_hash: r.get("definition_hash"),
        approved_hash: r.get("approved_hash"),
        approved_definition: opt_json(r.get("approved_definition"))?,
        approved_by: r.get("approved_by"),
        approved_at: opt_ts(r.get("approved_at"))?,
        policy: ToolPolicy {
            enabled: r.get("enabled"),
            risk: enum_parse(r.get("risk"))?,
            side_effect: enum_parse(r.get("side_effect"))?,
            requires_approval: r.get("requires_approval"),
        },
        present: r.get("present"),
        first_seen_at: parse_ts(r.get("first_seen_at"))?,
        last_seen_at: parse_ts(r.get("last_seen_at"))?,
        changed_at: opt_ts(r.get("changed_at"))?,
    })
}

fn call_from_row(r: &SqliteRow) -> Result<McpCallRecord, StorageError> {
    let id: String = r.get("id");
    let server_id: String = r.get("server_id");
    Ok(McpCallRecord {
        id: Uuid::parse_str(&id).map_err(|_| StorageError::Corrupt(format!("mcp call id {id}")))?,
        server_id: server_id
            .parse()
            .map_err(|_| StorageError::Corrupt(format!("mcp server id {server_id}")))?,
        tool: r.get("tool"),
        exposed_name: r.get("exposed_name"),
        company_id: r.get("company_id"),
        employee_id: r.get("employee_id"),
        task_ref: r.get("task_ref"),
        args_digest: r.get("args_digest"),
        approved_by: r.get("approved_by"),
        outcome: enum_parse(r.get("outcome"))?,
        error: r.get("error"),
        duration_ms: r.get::<i64, _>("duration_ms").max(0) as u64,
        result_bytes: r.get::<i64, _>("result_bytes").max(0) as u64,
        truncated: r.get("truncated"),
        at: parse_ts(r.get("at"))?,
    })
}

impl McpStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    // --- servers ---------------------------------------------------------

    pub async fn insert_server(&self, s: &McpServer) -> McpResult<()> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO mcp_servers ({SERVER_COLS}) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)"
        )))
        .bind(s.id.to_string())
        .bind(&s.name)
        .bind(&s.slug)
        .bind(serde_json::to_string(&s.transport).map_err(StorageError::from)?)
        .bind(s.enabled)
        .bind(serde_json::to_string(&s.scope).map_err(StorageError::from)?)
        .bind(enum_str(&s.trust)?)
        .bind(serde_json::to_string(&s.tool_defaults).map_err(StorageError::from)?)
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
        sqlx::query("UPDATE mcp_servers SET name=?, transport=?, enabled=?, scope=?, trust=?, tool_defaults=?, updated_at=? WHERE id=?")
            .bind(&s.name)
            .bind(serde_json::to_string(&s.transport).map_err(StorageError::from)?)
            .bind(s.enabled)
            .bind(serde_json::to_string(&s.scope).map_err(StorageError::from)?)
            .bind(enum_str(&s.trust)?)
            .bind(serde_json::to_string(&s.tool_defaults).map_err(StorageError::from)?)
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

    // --- tools ---------------------------------------------------------------

    pub async fn tools_of(&self, server: McpServerId) -> McpResult<Vec<StoredTool>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {TOOL_COLS} FROM mcp_tools WHERE server_id=? ORDER BY name"
        )))
        .bind(server.to_string())
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(tool_from_row).collect::<Result<_, _>>()?)
    }

    pub async fn all_tools(&self) -> McpResult<Vec<StoredTool>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {TOOL_COLS} FROM mcp_tools ORDER BY exposed_name"
        )))
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(tool_from_row).collect::<Result<_, _>>()?)
    }

    pub async fn tool(&self, server: McpServerId, name: &str) -> McpResult<Option<StoredTool>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {TOOL_COLS} FROM mcp_tools WHERE server_id=? AND name=?"
        )))
        .bind(server.to_string())
        .bind(name)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.as_ref().map(tool_from_row).transpose()?)
    }

    pub async fn tool_by_exposed_name(&self, exposed_name: &str) -> McpResult<Option<StoredTool>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {TOOL_COLS} FROM mcp_tools WHERE exposed_name=?"
        )))
        .bind(exposed_name)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.as_ref().map(tool_from_row).transpose()?)
    }

    /// Lower-cased exposed names already assigned to any tool.
    pub async fn exposed_names(&self) -> McpResult<Vec<String>> {
        let rows = sqlx::query("SELECT exposed_name FROM mcp_tools")
            .fetch_all(&self.pool)
            .await?;
        Ok(rows
            .iter()
            .map(|r| r.get::<String, _>("exposed_name").to_ascii_lowercase())
            .collect())
    }

    pub async fn insert_tool(&self, t: &StoredTool) -> McpResult<()> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO mcp_tools ({TOOL_COLS}) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)"
        )))
        .bind(t.server_id.to_string())
        .bind(&t.name)
        .bind(&t.exposed_name)
        .bind(&t.title)
        .bind(&t.description)
        .bind(t.input_schema.to_string())
        .bind(t.output_schema.as_ref().map(Value::to_string))
        .bind(t.annotations.as_ref().map(Value::to_string))
        .bind(&t.definition_hash)
        .bind(&t.approved_hash)
        .bind(t.approved_definition.as_ref().map(Value::to_string))
        .bind(&t.approved_by)
        .bind(t.approved_at.map(ts))
        .bind(t.policy.enabled)
        .bind(enum_str(&t.policy.risk)?)
        .bind(enum_str(&t.policy.side_effect)?)
        .bind(t.policy.requires_approval)
        .bind(t.present)
        .bind(ts(t.first_seen_at))
        .bind(ts(t.last_seen_at))
        .bind(t.changed_at.map(ts))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Record the definition a server currently advertises for a known tool.
    pub async fn update_tool_definition(
        &self,
        server: McpServerId,
        definition: &ToolDefinition,
        hash: &str,
        changed_at: Option<DateTime<Utc>>,
    ) -> McpResult<()> {
        sqlx::query(
            "UPDATE mcp_tools SET title=?, description=?, input_schema=?, output_schema=?, annotations=?, definition_hash=?, present=1, last_seen_at=?,
             changed_at=COALESCE(?, changed_at) WHERE server_id=? AND name=?",
        )
        .bind(&definition.title)
        .bind(&definition.description)
        .bind(definition.input_schema.to_string())
        .bind(definition.output_schema.as_ref().map(Value::to_string))
        .bind(definition.annotations.as_ref().map(Value::to_string))
        .bind(hash)
        .bind(ts(aai_core::now()))
        .bind(changed_at.map(ts))
        .bind(server.to_string())
        .bind(&definition.name)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn set_tool_present(
        &self,
        server: McpServerId,
        name: &str,
        present: bool,
    ) -> McpResult<()> {
        sqlx::query("UPDATE mcp_tools SET present=? WHERE server_id=? AND name=?")
            .bind(present)
            .bind(server.to_string())
            .bind(name)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn set_tool_policy(
        &self,
        server: McpServerId,
        name: &str,
        policy: &ToolPolicy,
    ) -> McpResult<()> {
        sqlx::query("UPDATE mcp_tools SET enabled=?, risk=?, side_effect=?, requires_approval=? WHERE server_id=? AND name=?")
            .bind(policy.enabled)
            .bind(enum_str(&policy.risk)?)
            .bind(enum_str(&policy.side_effect)?)
            .bind(policy.requires_approval)
            .bind(server.to_string())
            .bind(name)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Record that the user approved exactly the definition with `hash`.
    pub async fn approve_tool(
        &self,
        server: McpServerId,
        name: &str,
        hash: &str,
        definition: &Value,
        approved_by: &str,
    ) -> McpResult<()> {
        sqlx::query("UPDATE mcp_tools SET approved_hash=?, approved_definition=?, approved_by=?, approved_at=?, changed_at=NULL WHERE server_id=? AND name=?")
            .bind(hash)
            .bind(definition.to_string())
            .bind(approved_by)
            .bind(ts(aai_core::now()))
            .bind(server.to_string())
            .bind(name)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    // --- audit -----------------------------------------------------------------

    pub async fn insert_call(&self, c: &McpCallRecord) -> McpResult<()> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO mcp_calls ({CALL_COLS}) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)"
        )))
        .bind(c.id.to_string())
        .bind(c.server_id.to_string())
        .bind(&c.tool)
        .bind(&c.exposed_name)
        .bind(&c.company_id)
        .bind(&c.employee_id)
        .bind(&c.task_ref)
        .bind(&c.args_digest)
        .bind(&c.approved_by)
        .bind(enum_str(&c.outcome)?)
        .bind(&c.error)
        .bind(i64::try_from(c.duration_ms).unwrap_or(i64::MAX))
        .bind(i64::try_from(c.result_bytes).unwrap_or(i64::MAX))
        .bind(c.truncated)
        .bind(ts(c.at))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Most recent calls first, optionally for one server.
    pub async fn calls(
        &self,
        server: Option<McpServerId>,
        limit: i64,
    ) -> McpResult<Vec<McpCallRecord>> {
        let limit = limit.clamp(1, 1000);
        let rows = match server {
            Some(server) => {
                sqlx::query(sqlx::AssertSqlSafe(format!("SELECT {CALL_COLS} FROM mcp_calls WHERE server_id=? ORDER BY at DESC, id DESC LIMIT ?")))
                    .bind(server.to_string())
                    .bind(limit)
                    .fetch_all(&self.pool)
                    .await?
            }
            None => sqlx::query(sqlx::AssertSqlSafe(format!("SELECT {CALL_COLS} FROM mcp_calls ORDER BY at DESC, id DESC LIMIT ?"))).bind(limit).fetch_all(&self.pool).await?,
        };
        Ok(rows.iter().map(call_from_row).collect::<Result<_, _>>()?)
    }

    pub async fn insert_log(&self, entry: &McpLogEntry) -> McpResult<()> {
        sqlx::query(
            "INSERT INTO mcp_log (id, server_id, kind, summary, detail, at) VALUES (?,?,?,?,?,?)",
        )
        .bind(entry.id.to_string())
        .bind(entry.server_id.to_string())
        .bind(&entry.kind)
        .bind(&entry.summary)
        .bind(entry.detail.to_string())
        .bind(ts(entry.at))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Most recent log entries first, optionally for one server.
    pub async fn log(
        &self,
        server: Option<McpServerId>,
        limit: i64,
    ) -> McpResult<Vec<McpLogEntry>> {
        let limit = limit.clamp(1, 1000);
        let rows = match server {
            Some(server) => {
                sqlx::query("SELECT id, server_id, kind, summary, detail, at FROM mcp_log WHERE server_id=? ORDER BY at DESC, id DESC LIMIT ?")
                    .bind(server.to_string())
                    .bind(limit)
                    .fetch_all(&self.pool)
                    .await?
            }
            None => sqlx::query("SELECT id, server_id, kind, summary, detail, at FROM mcp_log ORDER BY at DESC, id DESC LIMIT ?").bind(limit).fetch_all(&self.pool).await?,
        };
        rows.iter()
            .map(|r| {
                let id: String = r.get("id");
                let server_id: String = r.get("server_id");
                Ok(McpLogEntry {
                    id: Uuid::parse_str(&id)
                        .map_err(|_| StorageError::Corrupt(format!("mcp log id {id}")))?,
                    server_id: server_id
                        .parse()
                        .map_err(|_| StorageError::Corrupt(format!("mcp server id {server_id}")))?,
                    kind: r.get("kind"),
                    summary: r.get("summary"),
                    detail: serde_json::from_str(r.get("detail")).map_err(StorageError::from)?,
                    at: parse_ts(r.get("at"))?,
                })
            })
            .collect::<Result<_, StorageError>>()
            .map_err(McpError::from)
    }

    // --- workforce approvals ---------------------------------------------------

    /// The owner's approval to let employees use the server's tools, if any.
    pub async fn workforce_approval(
        &self,
        id: McpServerId,
    ) -> McpResult<Option<crate::manager::WorkforceApproval>> {
        let row = sqlx::query("SELECT tool_list_hash, risk_overrides, approved_by, approved_at FROM mcp_workforce_approvals WHERE server_id=?")
            .bind(id.to_string())
            .fetch_optional(&self.pool)
            .await?;
        match row {
            Some(r) => Ok(Some(crate::manager::WorkforceApproval {
                tool_list_hash: r.get("tool_list_hash"),
                risk_overrides: serde_json::from_str(r.get("risk_overrides"))
                    .map_err(StorageError::from)?,
                approved_by: r.get("approved_by"),
                approved_at: parse_ts(r.get("approved_at"))?,
            })),
            None => Ok(None),
        }
    }

    pub async fn set_workforce_approval(
        &self,
        id: McpServerId,
        approval: &crate::manager::WorkforceApproval,
    ) -> McpResult<()> {
        let overrides =
            serde_json::to_string(&approval.risk_overrides).map_err(StorageError::from)?;
        sqlx::query(
            "INSERT INTO mcp_workforce_approvals (server_id, tool_list_hash, risk_overrides, approved_by, approved_at) VALUES (?,?,?,?,?)
             ON CONFLICT(server_id) DO UPDATE SET tool_list_hash=excluded.tool_list_hash, risk_overrides=excluded.risk_overrides,
             approved_by=excluded.approved_by, approved_at=excluded.approved_at",
        )
        .bind(id.to_string())
        .bind(&approval.tool_list_hash)
        .bind(overrides)
        .bind(&approval.approved_by)
        .bind(ts(approval.approved_at))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Remove the approval. Returns whether there was one.
    pub async fn clear_workforce_approval(&self, id: McpServerId) -> McpResult<bool> {
        let done = sqlx::query("DELETE FROM mcp_workforce_approvals WHERE server_id=?")
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected() > 0)
    }
}
