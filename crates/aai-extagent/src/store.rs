//! Persistence: owner-configured specs and launch approvals (migration 0049).
//! All SQL is constant text with bound parameters.

use crate::error::{ExtAgentError, ExtResult};
use crate::spec::ExternalAgentSpec;
use aai_core::id::{CompanyId, EmployeeId};
use aai_storage::{Db, parse_ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use sqlx::sqlite::SqliteRow;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredSpec {
    pub spec: ExternalAgentSpec,
    pub digest: String,
    pub enabled: bool,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalScope {
    /// First use of this exact spec in this company.
    Spec,
    /// One launch.
    Launch,
}

impl ApprovalScope {
    fn as_str(self) -> &'static str {
        match self {
            Self::Spec => "spec",
            Self::Launch => "launch",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalState {
    Pending,
    Approved,
    Rejected,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalRecord {
    pub id: String,
    pub company_id: CompanyId,
    pub spec_id: String,
    pub spec_digest: String,
    pub scope: ApprovalScope,
    pub launch_ref: String,
    pub employee_id: EmployeeId,
    pub state: ApprovalState,
    pub reason: String,
    pub created_at: DateTime<Utc>,
    pub decided_at: Option<DateTime<Utc>>,
    pub consumed: bool,
}

/// Column list as a literal, so queries are `concat!`ed compile-time constants.
macro_rules! approval_columns {
    () => {
        "id, company_id, spec_id, spec_digest, scope, launch_ref, employee_id, status, reason, created_at, decided_at, consumed_at"
    };
}

#[derive(Clone)]
pub struct ExtAgentStore {
    db: Db,
    /// Where further accounts keep their folders ([`crate::accounts`]).
    accounts_dir: Option<PathBuf>,
}

fn ts(t: DateTime<Utc>) -> String {
    t.to_rfc3339()
}

fn corrupt(msg: String) -> ExtAgentError {
    ExtAgentError::Storage(aai_storage::StorageError::Corrupt(msg))
}

impl ExtAgentStore {
    pub fn new(db: Db) -> Self {
        Self {
            db,
            accounts_dir: None,
        }
    }

    /// Where the folders of further accounts are. Without it a further
    /// account is refused everywhere.
    pub fn with_accounts_dir(mut self, dir: PathBuf) -> Self {
        self.accounts_dir = Some(dir);
        self
    }

    /// The folder of the further account `id`: always named after the id.
    pub fn account_dir(&self, id: &str) -> Option<PathBuf> {
        self.accounts_dir.as_ref().map(|d| d.join(id))
    }

    /// Validate and insert or replace a spec. A changed spec has a new
    /// digest, so earlier approvals no longer apply to it.
    pub async fn save_spec(&self, spec: &ExternalAgentSpec) -> ExtResult<StoredSpec> {
        spec.validate()?;
        let digest = spec.digest()?;
        let now = Utc::now();
        sqlx::query(
            "INSERT INTO external_agent_specs (id, spec_json, spec_digest, enabled, created_at, updated_at) \
             VALUES (?, ?, ?, 1, ?, ?) \
             ON CONFLICT(id) DO UPDATE SET spec_json = excluded.spec_json, \
             spec_digest = excluded.spec_digest, updated_at = excluded.updated_at",
        )
        .bind(&spec.id)
        .bind(serde_json::to_string(spec)?)
        .bind(&digest)
        .bind(ts(now))
        .bind(ts(now))
        .execute(self.db.pool())
        .await?;
        self.get_spec(&spec.id)
            .await?
            .ok_or_else(|| ExtAgentError::NotFound {
                entity: "external agent",
                id: spec.id.clone(),
            })
    }

    pub async fn get_spec(&self, id: &str) -> ExtResult<Option<StoredSpec>> {
        let row = sqlx::query(
            "SELECT spec_json, spec_digest, enabled, updated_at FROM external_agent_specs WHERE id = ?",
        )
        .bind(id)
        .fetch_optional(self.db.pool())
        .await?;
        row.map(|r| self.spec_from_row(&r)).transpose()
    }

    pub async fn list_specs(&self) -> ExtResult<Vec<StoredSpec>> {
        let rows = sqlx::query(
            "SELECT spec_json, spec_digest, enabled, updated_at FROM external_agent_specs ORDER BY id",
        )
        .fetch_all(self.db.pool())
        .await?;
        rows.iter().map(|r| self.spec_from_row(r)).collect()
    }

    pub async fn set_enabled(&self, id: &str, enabled: bool) -> ExtResult<()> {
        let done =
            sqlx::query("UPDATE external_agent_specs SET enabled = ?, updated_at = ? WHERE id = ?")
                .bind(enabled)
                .bind(ts(Utc::now()))
                .bind(id)
                .execute(self.db.pool())
                .await?;
        if done.rows_affected() == 0 {
            return Err(ExtAgentError::NotFound {
                entity: "external agent",
                id: id.into(),
            });
        }
        Ok(())
    }

    pub async fn delete_spec(&self, id: &str) -> ExtResult<bool> {
        let done = sqlx::query("DELETE FROM external_agent_specs WHERE id = ?")
            .bind(id)
            .execute(self.db.pool())
            .await?;
        Ok(done.rows_affected() > 0)
    }

    /// The most recent approval for exactly this spec version, scope and
    /// launch. One for a launch belongs to the employee it was asked for;
    /// one for a spec to the whole company.
    pub async fn find_approval(
        &self,
        company: CompanyId,
        spec_id: &str,
        digest: &str,
        scope: ApprovalScope,
        launch_ref: &str,
        employee: EmployeeId,
    ) -> ExtResult<Option<ApprovalRecord>> {
        const SQL: &str = concat!(
            "SELECT ",
            approval_columns!(),
            " FROM external_agent_approvals WHERE company_id = ? AND spec_id = ? AND spec_digest = ? \
             AND scope = ? AND launch_ref = ? AND (scope <> 'launch' OR employee_id = ?) ORDER BY created_at DESC, id DESC LIMIT 1"
        );
        let row = sqlx::query(SQL)
            .bind(company.to_string())
            .bind(spec_id)
            .bind(digest)
            .bind(scope.as_str())
            .bind(launch_ref)
            .bind(employee.to_string())
            .fetch_optional(self.db.pool())
            .await?;
        row.map(|r| approval_from_row(&r)).transpose()
    }

    /// The most recent approval asked for by a launch, whatever its spec
    /// version or scope: what a parked task waits on.
    pub async fn latest_for_launch(&self, launch_ref: &str) -> ExtResult<Option<ApprovalRecord>> {
        const SQL: &str = concat!(
            "SELECT ",
            approval_columns!(),
            " FROM external_agent_approvals WHERE launch_ref = ? ORDER BY created_at DESC, id DESC LIMIT 1"
        );
        let row = sqlx::query(SQL)
            .bind(launch_ref)
            .fetch_optional(self.db.pool())
            .await?;
        row.map(|r| approval_from_row(&r)).transpose()
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn request_approval(
        &self,
        company: CompanyId,
        spec_id: &str,
        digest: &str,
        scope: ApprovalScope,
        launch_ref: &str,
        employee: EmployeeId,
        reason: &str,
    ) -> ExtResult<ApprovalRecord> {
        if let Some(existing) = self
            .find_approval(company, spec_id, digest, scope, launch_ref, employee)
            .await?
            && existing.state == ApprovalState::Pending
        {
            return Ok(existing);
        }
        let id = uuid::Uuid::now_v7().to_string();
        sqlx::query(
            "INSERT INTO external_agent_approvals \
             (id, company_id, spec_id, spec_digest, scope, launch_ref, employee_id, status, reason, created_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, 'pending', ?, ?)",
        )
        .bind(&id)
        .bind(company.to_string())
        .bind(spec_id)
        .bind(digest)
        .bind(scope.as_str())
        .bind(launch_ref)
        .bind(employee.to_string())
        .bind(reason)
        .bind(ts(Utc::now()))
        .execute(self.db.pool())
        .await?;
        self.get_approval(&id).await
    }

    pub async fn get_approval(&self, id: &str) -> ExtResult<ApprovalRecord> {
        const SQL: &str = concat!(
            "SELECT ",
            approval_columns!(),
            " FROM external_agent_approvals WHERE id = ?"
        );
        let row = sqlx::query(SQL)
            .bind(id)
            .fetch_optional(self.db.pool())
            .await?
            .ok_or_else(|| ExtAgentError::NotFound {
                entity: "external agent approval",
                id: id.into(),
            })?;
        approval_from_row(&row)
    }

    pub async fn pending_approvals(&self) -> ExtResult<Vec<ApprovalRecord>> {
        const SQL: &str = concat!(
            "SELECT ",
            approval_columns!(),
            " FROM external_agent_approvals WHERE status = 'pending' ORDER BY created_at"
        );
        let rows = sqlx::query(SQL).fetch_all(self.db.pool()).await?;
        rows.iter().map(approval_from_row).collect()
    }

    /// First uses whose last answer was no.
    pub async fn refused_first_uses(&self) -> ExtResult<Vec<ApprovalRecord>> {
        const SQL: &str = concat!(
            "SELECT ",
            approval_columns!(),
            " FROM external_agent_approvals a WHERE scope = 'spec' AND status = 'rejected' \
             AND NOT EXISTS (SELECT 1 FROM external_agent_approvals b \
             WHERE b.company_id = a.company_id AND b.spec_id = a.spec_id \
             AND b.spec_digest = a.spec_digest AND b.scope = 'spec' AND b.launch_ref = a.launch_ref \
             AND (b.created_at, b.id) > (a.created_at, a.id)) ORDER BY created_at"
        );
        let rows = sqlx::query(SQL).fetch_all(self.db.pool()).await?;
        rows.iter().map(approval_from_row).collect()
    }

    /// The owner's decision. Only a pending request can be decided.
    pub async fn decide(&self, id: &str, approve: bool) -> ExtResult<ApprovalRecord> {
        let done = sqlx::query(
            "UPDATE external_agent_approvals SET status = ?, decided_at = ? WHERE id = ? AND status = 'pending'",
        )
        .bind(if approve { "approved" } else { "rejected" })
        .bind(ts(Utc::now()))
        .bind(id)
        .execute(self.db.pool())
        .await?;
        if done.rows_affected() == 0 {
            let current = self.get_approval(id).await?;
            return Err(ExtAgentError::Conflict(format!(
                "approval {id} is already {:?}",
                current.state
            )));
        }
        self.get_approval(id).await
    }

    /// Use a launch-scoped approval exactly once.
    pub async fn consume(&self, id: &str) -> ExtResult<()> {
        let done = sqlx::query(
            "UPDATE external_agent_approvals SET consumed_at = ? \
             WHERE id = ? AND status = 'approved' AND consumed_at IS NULL",
        )
        .bind(ts(Utc::now()))
        .bind(id)
        .execute(self.db.pool())
        .await?;
        if done.rows_affected() == 0 {
            return Err(ExtAgentError::Conflict(format!(
                "approval {id} is not an unused approval"
            )));
        }
        Ok(())
    }

    fn spec_from_row(&self, r: &SqliteRow) -> ExtResult<StoredSpec> {
        let json: String = r.try_get("spec_json")?;
        let mut spec: ExternalAgentSpec = serde_json::from_str(&json)?;
        if spec.account_of.is_some() {
            spec.account_dir = self.account_dir(&spec.id);
        }
        let updated: String = r.try_get("updated_at")?;
        Ok(StoredSpec {
            spec,
            digest: r.try_get("spec_digest")?,
            enabled: r.try_get("enabled")?,
            updated_at: parse_ts(&updated)?,
        })
    }
}

fn approval_from_row(r: &SqliteRow) -> ExtResult<ApprovalRecord> {
    let scope = match r.try_get::<String, _>("scope")?.as_str() {
        "spec" => ApprovalScope::Spec,
        "launch" => ApprovalScope::Launch,
        other => return Err(corrupt(format!("approval scope {other:?}"))),
    };
    let state = match r.try_get::<String, _>("status")?.as_str() {
        "pending" => ApprovalState::Pending,
        "approved" => ApprovalState::Approved,
        "rejected" => ApprovalState::Rejected,
        other => return Err(corrupt(format!("approval status {other:?}"))),
    };
    let company: String = r.try_get("company_id")?;
    let employee: String = r.try_get("employee_id")?;
    let created: String = r.try_get("created_at")?;
    let decided: Option<String> = r.try_get("decided_at")?;
    let consumed: Option<String> = r.try_get("consumed_at")?;
    Ok(ApprovalRecord {
        id: r.try_get("id")?,
        company_id: company
            .parse()
            .map_err(|e| corrupt(format!("company id {company:?}: {e}")))?,
        spec_id: r.try_get("spec_id")?,
        spec_digest: r.try_get("spec_digest")?,
        scope,
        launch_ref: r.try_get("launch_ref")?,
        employee_id: employee
            .parse()
            .map_err(|e| corrupt(format!("employee id {employee:?}: {e}")))?,
        state,
        reason: r.try_get("reason")?,
        created_at: parse_ts(&created)?,
        decided_at: decided.as_deref().map(parse_ts).transpose()?,
        consumed: consumed.is_some(),
    })
}
