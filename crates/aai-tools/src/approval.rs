//! Persisted human approvals for tool calls.
//!
//! When the company's policy holds a call, the gatekeeper stores the exact
//! arguments here and tells the agent to wait. A human approves or rejects;
//! an approved request can then be executed exactly once through
//! [`crate::ToolRegistry::invoke_approved`]. Every transition is a conditional
//! `UPDATE`, so two racing decisions or two racing executions cannot both win.

use crate::descriptor::Effect;
use crate::error::ToolError;
use crate::outgoing::{CredentialVault, MemoryVault, OutgoingHold};
use aai_core::RiskLevel;
use aai_core::id::{CompanyId, EmployeeId, RunId, TaskId};
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{Row, SqlitePool};
use std::fmt;
use std::str::FromStr;
use std::sync::Arc;
use uuid::Uuid;

mod edits;

pub use edits::{ApprovalEdit, EditedCall};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ApprovalId(pub Uuid);

impl ApprovalId {
    pub fn new() -> Self {
        Self(Uuid::now_v7())
    }
}

impl Default for ApprovalId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for ApprovalId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for ApprovalId {
    type Err = uuid::Error;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Uuid::parse_str(s).map(Self)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalStatus {
    Pending,
    /// Approved by a human and not yet executed.
    Approved,
    Rejected,
    /// The approved call has been claimed for its single execution.
    Executed,
}

/// A tool call waiting for (or having received) a human decision.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApprovalRequest {
    pub id: ApprovalId,
    pub tool: String,
    pub tool_version: String,
    /// The exact arguments that will run if approved. When [`Self::outgoing`]
    /// is set, the secrets are cut out here and kept by the vault.
    pub arguments: serde_json::Value,
    pub args_digest: String,
    /// Human-readable description of the action.
    pub summary: String,
    pub risk: RiskLevel,
    pub effect: Effect,
    pub run_id: RunId,
    pub employee_id: EmployeeId,
    pub task_id: Option<TaskId>,
    pub company_id: Option<CompanyId>,
    /// The workspace the call was made in; execution is refused anywhere else.
    pub workspace_root: String,
    pub status: ApprovalStatus,
    pub decided_by: Option<String>,
    pub decision_note: Option<String>,
    /// Audit outcome of the single execution, once it has happened.
    pub outcome: Option<String>,
    pub created_at: DateTime<Utc>,
    pub decided_at: Option<DateTime<Utc>>,
    pub executed_at: Option<DateTime<Utc>>,
    /// Set when the call was held because it would send out a secret.
    #[serde(default)]
    pub outgoing: Option<OutgoingHold>,
}

/// SHA-256 over a canonical (key-sorted) rendering of the arguments.
pub fn args_digest(args: &serde_json::Value) -> String {
    let mut canonical = String::new();
    write_canonical(args, &mut canonical);
    let hash = Sha256::digest(canonical.as_bytes());
    let mut out = String::with_capacity(hash.len() * 2);
    for byte in hash.iter() {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn write_canonical(v: &serde_json::Value, out: &mut String) {
    match v {
        serde_json::Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (i, k) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::Value::String(k.clone()).to_string());
                out.push(':');
                write_canonical(&map[k], out);
            }
            out.push('}');
        }
        serde_json::Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical(item, out);
            }
            out.push(']');
        }
        scalar => out.push_str(&scalar.to_string()),
    }
}

/// Repository over the `tool_approvals` table.
#[derive(Clone)]
pub struct ApprovalStore {
    pool: SqlitePool,
    vault: Arc<dyn CredentialVault>,
}

const COLS: &str = "id, tool, tool_version, arguments, args_digest, summary, risk, effect, run_id, employee_id, task_id, company_id, \
                    workspace_root, status, decided_by, decision_note, outcome, created_at, decided_at, executed_at, outgoing";

impl ApprovalStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            vault: Arc::new(MemoryVault::default()),
        }
    }

    pub(crate) fn set_vault(&mut self, vault: Arc<dyn CredentialVault>) {
        self.vault = vault;
    }

    pub(crate) fn vault(&self) -> &dyn CredentialVault {
        self.vault.as_ref()
    }

    /// Forget what was cut out of a request that is decided, or that is about
    /// to be deleted.
    pub async fn discard_hidden(&self, request: &ApprovalRequest) {
        if request.outgoing.is_some()
            && let Err(e) = self.vault.discard(request.id).await
        {
            tracing::error!(approval = %request.id, error = %e, "the hidden part of a held call could not be deleted from the credential store");
        }
    }

    pub(crate) async fn insert(&self, r: &ApprovalRequest) -> Result<(), ToolError> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO tool_approvals ({COLS}) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)"
        )))
        .bind(r.id.to_string())
        .bind(&r.tool)
        .bind(&r.tool_version)
        .bind(serde_json::to_string(&r.arguments)?)
        .bind(&r.args_digest)
        .bind(&r.summary)
        .bind(enum_str(&r.risk)?)
        .bind(enum_str(&r.effect)?)
        .bind(r.run_id.to_string())
        .bind(r.employee_id.to_string())
        .bind(r.task_id.map(|t| t.to_string()))
        .bind(r.company_id.map(|c| c.to_string()))
        .bind(&r.workspace_root)
        .bind(enum_str(&r.status)?)
        .bind(&r.decided_by)
        .bind(&r.decision_note)
        .bind(&r.outcome)
        .bind(ts(r.created_at))
        .bind(r.decided_at.map(ts))
        .bind(r.executed_at.map(ts))
        .bind(r.outgoing.as_ref().map(serde_json::to_string).transpose()?)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// An identical call from the same run that is still waiting, if any.
    pub(crate) async fn find_pending(
        &self,
        run_id: RunId,
        tool: &str,
        digest: &str,
    ) -> Result<Option<ApprovalRequest>, ToolError> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM tool_approvals WHERE run_id=? AND tool=? AND args_digest=? AND status='pending' ORDER BY created_at LIMIT 1"
        )))
        .bind(run_id.to_string())
        .bind(tool)
        .bind(digest)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| from_row(&r)).transpose()?)
    }

    pub async fn get(&self, id: ApprovalId) -> Result<Option<ApprovalRequest>, ToolError> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM tool_approvals WHERE id=?"
        )))
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| from_row(&r)).transpose()?)
    }

    /// Requests awaiting a decision, oldest first, optionally for one company.
    pub async fn list_pending(
        &self,
        company: Option<CompanyId>,
    ) -> Result<Vec<ApprovalRequest>, ToolError> {
        self.list(Some(ApprovalStatus::Pending), company, 500).await
    }

    /// Requests filtered by status and/or company, oldest first.
    pub async fn list(
        &self,
        status: Option<ApprovalStatus>,
        company: Option<CompanyId>,
        limit: i64,
    ) -> Result<Vec<ApprovalRequest>, ToolError> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM tool_approvals WHERE (?1 IS NULL OR status=?1) AND (?2 IS NULL OR company_id=?2) ORDER BY created_at, id LIMIT ?3"
        )))
        .bind(status.map(|s| enum_str(&s)).transpose()?)
        .bind(company.map(|c| c.to_string()))
        .bind(limit.clamp(1, 1000))
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(from_row).collect::<Result<Vec<_>, _>>()?)
    }

    /// Approve a pending request. Fails if it was already decided.
    pub async fn approve(
        &self,
        id: ApprovalId,
        decided_by: &str,
        note: Option<&str>,
    ) -> Result<ApprovalRequest, ToolError> {
        self.decide(id, ApprovalStatus::Approved, decided_by, note)
            .await
    }

    /// Reject a pending request. A rejected request can never run.
    pub async fn reject(
        &self,
        id: ApprovalId,
        decided_by: &str,
        reason: Option<&str>,
    ) -> Result<ApprovalRequest, ToolError> {
        self.decide(id, ApprovalStatus::Rejected, decided_by, reason)
            .await
    }

    async fn decide(
        &self,
        id: ApprovalId,
        to: ApprovalStatus,
        decided_by: &str,
        note: Option<&str>,
    ) -> Result<ApprovalRequest, ToolError> {
        if decided_by.trim().is_empty() {
            return Err(ToolError::InvalidArguments(
                "an approval decision must name who made it".into(),
            ));
        }
        let changed =
            sqlx::query("UPDATE tool_approvals SET status=?, decided_by=?, decision_note=?, decided_at=? WHERE id=? AND status='pending'")
                .bind(enum_str(&to)?)
                .bind(decided_by)
                .bind(note)
                .bind(ts(aai_core::now()))
                .bind(id.to_string())
                .execute(&self.pool)
                .await?
                .rows_affected();
        let current = self.get(id).await?.ok_or_else(|| ToolError::NotFound {
            entity: "approval request",
            id: id.to_string(),
        })?;
        if changed == 0 {
            return Err(ToolError::ApprovalState(format!(
                "approval {id} was already decided ({})",
                enum_str(&current.status)?
            )));
        }
        if to == ApprovalStatus::Rejected {
            self.discard_hidden(&current).await;
        }
        Ok(current)
    }

    /// Take back an approval whose call never ran, so that it never will.
    /// `why` is added to the decision's note. False when it was not (or no
    /// longer) approved and unrun; whoever claims it first wins.
    pub async fn withdraw_unrun(&self, id: ApprovalId, why: &str) -> Result<bool, ToolError> {
        let changed = sqlx::query(
            "UPDATE tool_approvals SET status='rejected', \
             decision_note=CASE WHEN COALESCE(decision_note,'')='' THEN ?1 ELSE decision_note || '; ' || ?1 END \
             WHERE id=?2 AND status='approved'",
        )
        .bind(why)
        .bind(id.to_string())
        .execute(&self.pool)
        .await?
        .rows_affected();
        if changed == 1
            && let Some(request) = self.get(id).await?
        {
            self.discard_hidden(&request).await;
        }
        Ok(changed == 1)
    }

    /// Atomically move `approved -> executed`. Returns false if the request is
    /// not (or no longer) approved, which is what makes execution single-use.
    pub(crate) async fn claim(&self, id: ApprovalId) -> Result<bool, ToolError> {
        let changed = sqlx::query("UPDATE tool_approvals SET status='executed', executed_at=? WHERE id=? AND status='approved'")
            .bind(ts(aai_core::now()))
            .bind(id.to_string())
            .execute(&self.pool)
            .await?
            .rows_affected();
        Ok(changed == 1)
    }

    pub(crate) async fn record_outcome(
        &self,
        id: ApprovalId,
        outcome: &str,
    ) -> Result<(), ToolError> {
        sqlx::query("UPDATE tool_approvals SET outcome=? WHERE id=?")
            .bind(outcome)
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}

pub(crate) fn enum_str<T: Serialize>(v: &T) -> Result<String, StorageError> {
    match serde_json::to_value(v)? {
        serde_json::Value::String(s) => Ok(s),
        other => Err(StorageError::Corrupt(format!(
            "enum did not serialize to a string: {other}"
        ))),
    }
}

pub(crate) fn enum_parse<T: serde::de::DeserializeOwned>(s: String) -> Result<T, StorageError> {
    Ok(serde_json::from_value(serde_json::Value::String(s))?)
}

pub(crate) fn parse_id<T: FromStr>(what: &str, s: &str) -> Result<T, StorageError> {
    s.parse()
        .map_err(|_| StorageError::Corrupt(format!("{what} {s:?}")))
}

fn from_row(r: &sqlx::sqlite::SqliteRow) -> Result<ApprovalRequest, StorageError> {
    let opt_ts = |col: &str| {
        r.get::<Option<String>, _>(col)
            .map(|s| parse_ts(&s))
            .transpose()
    };
    Ok(ApprovalRequest {
        id: parse_id("approval id", r.get("id"))?,
        tool: r.get("tool"),
        tool_version: r.get("tool_version"),
        arguments: serde_json::from_str(r.get("arguments"))?,
        args_digest: r.get("args_digest"),
        summary: r.get("summary"),
        risk: enum_parse(r.get("risk"))?,
        effect: enum_parse(r.get("effect"))?,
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
        workspace_root: r.get("workspace_root"),
        status: enum_parse(r.get("status"))?,
        decided_by: r.get("decided_by"),
        decision_note: r.get("decision_note"),
        outcome: r.get("outcome"),
        created_at: parse_ts(r.get("created_at"))?,
        decided_at: opt_ts("decided_at")?,
        executed_at: opt_ts("executed_at")?,
        outgoing: r
            .get::<Option<String>, _>("outgoing")
            .map(|s| serde_json::from_str(&s))
            .transpose()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn digest_is_stable_across_key_order_and_sensitive_to_values() {
        let a = args_digest(&json!({"path": "a.txt", "n": 1, "nested": {"x": [1, 2], "y": null}}));
        let b = args_digest(&json!({"nested": {"y": null, "x": [1, 2]}, "n": 1, "path": "a.txt"}));
        assert_eq!(a, b);
        assert_eq!(a.len(), 64);
        assert_ne!(
            a,
            args_digest(&json!({"path": "b.txt", "n": 1, "nested": {"x": [1, 2], "y": null}}))
        );
        assert_ne!(
            args_digest(&json!({"x": [1, 2]})),
            args_digest(&json!({"x": [2, 1]}))
        );
    }
}
