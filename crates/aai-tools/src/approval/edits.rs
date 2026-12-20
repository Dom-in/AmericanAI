//! Approving a held call with its outgoing text changed by the person who
//! approves it.
//!
//! The edit and the approval are one transaction: there is never a pending
//! request whose text is not what the employee wrote, nor an approval that
//! covers a text nobody confirmed. The original stays in
//! `tool_approval_edits`.

use super::{
    ApprovalId, ApprovalRequest, ApprovalStatus, ApprovalStore, args_digest, enum_parse, enum_str,
    parse_id,
};
use crate::error::ToolError;
use aai_core::RiskLevel;
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::Row;

/// An edited call that passed [`crate::ToolRegistry::recheck_edited`].
#[derive(Debug, Clone, PartialEq)]
pub struct EditedCall {
    pub arguments: Value,
    /// Names of the arguments whose text changed.
    pub fields: Vec<String>,
    /// The tool's description of the edited call.
    pub summary: String,
    /// Never below the risk the request was held at.
    pub risk: RiskLevel,
}

/// What an approved request looked like before the person changed its text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApprovalEdit {
    pub approval_id: ApprovalId,
    pub original_arguments: Value,
    pub original_digest: String,
    pub original_summary: String,
    pub original_risk: RiskLevel,
    pub edited_digest: String,
    pub fields: Vec<String>,
    pub edited_by: String,
    pub edited_at: DateTime<Utc>,
}

impl ApprovalStore {
    /// Approve a pending request with edited text. `seen_digest` is the
    /// digest of the request the person was looking at. Fails, changing
    /// nothing, when the request was already decided or is another one.
    pub async fn approve_edited(
        &self,
        id: ApprovalId,
        seen_digest: &str,
        edited: &EditedCall,
        decided_by: &str,
        note: Option<&str>,
    ) -> Result<ApprovalRequest, ToolError> {
        if decided_by.trim().is_empty() {
            return Err(ToolError::InvalidArguments(
                "an approval decision must name who made it".into(),
            ));
        }
        let digest = args_digest(&edited.arguments);
        let now = ts(aai_core::now());
        let pending = enum_str(&ApprovalStatus::Pending)?;
        let mut tx = self.pool.begin().await?;
        // Copy the original first, and only while it is still undecided.
        let kept = sqlx::query(
            "INSERT INTO tool_approval_edits (approval_id, original_arguments, original_digest, original_summary, \
                 original_risk, edited_digest, fields, edited_by, edited_at)
             SELECT id, arguments, args_digest, summary, risk, ?, ?, ?, ? FROM tool_approvals
             WHERE id=? AND status=? AND args_digest=?",
        )
        .bind(&digest)
        .bind(serde_json::to_string(&edited.fields)?)
        .bind(decided_by)
        .bind(&now)
        .bind(id.to_string())
        .bind(&pending)
        .bind(seen_digest)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if kept == 1 {
            sqlx::query(
                "UPDATE tool_approvals SET arguments=?, args_digest=?, summary=?, risk=?, status=?, decided_by=?, \
                     decision_note=?, decided_at=? WHERE id=? AND status=? AND args_digest=?",
            )
            .bind(serde_json::to_string(&edited.arguments)?)
            .bind(&digest)
            .bind(&edited.summary)
            .bind(enum_str(&edited.risk)?)
            .bind(enum_str(&ApprovalStatus::Approved)?)
            .bind(decided_by)
            .bind(note)
            .bind(&now)
            .bind(id.to_string())
            .bind(&pending)
            .bind(seen_digest)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
        } else {
            tx.rollback().await?;
        }
        let current = self.get(id).await?.ok_or_else(|| ToolError::NotFound {
            entity: "approval request",
            id: id.to_string(),
        })?;
        if kept != 1 {
            return Err(ToolError::ApprovalState(
                if current.status == ApprovalStatus::Pending {
                    format!("approval {id} is not the request that was shown; look at it again")
                } else {
                    format!(
                        "approval {id} was already decided ({})",
                        enum_str(&current.status)?
                    )
                },
            ));
        }
        Ok(current)
    }

    /// The text a request had before it was edited, if it was.
    pub async fn edit_of(&self, id: ApprovalId) -> Result<Option<ApprovalEdit>, ToolError> {
        let row = sqlx::query(
            "SELECT approval_id, original_arguments, original_digest, original_summary, original_risk, edited_digest, \
                 fields, edited_by, edited_at FROM tool_approval_edits WHERE approval_id=?",
        )
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|r| from_row(&r)).transpose()?)
    }
}

fn from_row(r: &sqlx::sqlite::SqliteRow) -> Result<ApprovalEdit, StorageError> {
    Ok(ApprovalEdit {
        approval_id: parse_id("approval id", r.get("approval_id"))?,
        original_arguments: serde_json::from_str(r.get("original_arguments"))?,
        original_digest: r.get("original_digest"),
        original_summary: r.get("original_summary"),
        original_risk: enum_parse(r.get("original_risk"))?,
        edited_digest: r.get("edited_digest"),
        fields: serde_json::from_str(r.get("fields"))?,
        edited_by: r.get("edited_by"),
        edited_at: parse_ts(r.get("edited_at"))?,
    })
}
