//! SQLite persistence for sessions, revisions, replans and the applied-items
//! map. Every statement is a literal; nothing is held open across queries.

use crate::error::{PlannerError, PlannerResult};
use crate::ids::{PlanSessionId, ReplanId};
use crate::replan::{Replan, ReplanRecord, ReplanRequest, ReplanStatus};
use crate::session::{
    ApprovalRecord, NewSession, PlannerActor, PlanningSession, Revision, RevisionInput,
    SessionStatus,
};
use crate::view::{ContextDocument, OriginScope};
use aai_core::id::{CompanyId, ProjectId, TaskId};
use aai_storage::{Db, StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sqlx::Row;
use sqlx::sqlite::SqliteRow;
use std::collections::BTreeMap;

/// What a session was started with, as stored in `planner_sessions.request`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredRequest {
    requested_by: PlannerActor,
    #[serde(default)]
    context: Vec<ContextDocument>,
}

/// One entry of the applied-items map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AppliedItem {
    pub kind: String,
    pub key: String,
    pub created_id: String,
}

#[derive(Clone)]
pub(crate) struct Store {
    db: Db,
}

fn corrupt(what: &str, detail: impl std::fmt::Display) -> PlannerError {
    PlannerError::Storage(StorageError::Corrupt(format!("{what}: {detail}")))
}

fn json<T: DeserializeOwned>(what: &str, text: &str) -> PlannerResult<T> {
    serde_json::from_str(text).map_err(|e| corrupt(what, e))
}

fn opt_json<T: DeserializeOwned>(what: &str, text: Option<String>) -> PlannerResult<Option<T>> {
    text.map(|t| json(what, &t)).transpose()
}

fn count(what: &str, n: i64) -> PlannerResult<u32> {
    u32::try_from(n).map_err(|_| corrupt(what, n))
}

impl Store {
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    // ----- sessions -----

    pub async fn insert_session(
        &self,
        id: PlanSessionId,
        new: &NewSession,
        now: DateTime<Utc>,
    ) -> PlannerResult<()> {
        let request = StoredRequest {
            requested_by: new.requested_by.clone(),
            context: new.context.clone(),
        };
        sqlx::query(
            "INSERT INTO planner_sessions (id, company_id, objective, status, request, created_at, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(id.to_string())
        .bind(new.company.to_string())
        .bind(&new.objective)
        .bind(SessionStatus::Drafting.as_str())
        .bind(serde_json::to_string(&request)?)
        .bind(ts(now))
        .bind(ts(now))
        .execute(self.db.pool())
        .await?;
        Ok(())
    }

    fn session_from_row(
        row: &SqliteRow,
        revisions: Vec<Revision>,
    ) -> PlannerResult<PlanningSession> {
        let id: String = row.get("id");
        let company: String = row.get("company_id");
        let status: String = row.get("status");
        let request: StoredRequest = json("session request", row.get("request"))?;
        let project: Option<String> = row.get("project_id");
        Ok(PlanningSession {
            id: id.parse().map_err(|e| corrupt("session id", e))?,
            company: company
                .parse::<CompanyId>()
                .map_err(|e| corrupt("session company id", e))?,
            requested_by: request.requested_by,
            objective: row.get("objective"),
            status: status.parse().map_err(|e: String| corrupt("session", e))?,
            failure_reason: row.get("failure_reason"),
            revisions,
            answers: json::<BTreeMap<String, String>>("session answers", row.get("answers"))?,
            context: request.context,
            pending_input: opt_json("session pending input", row.get("pending_input"))?,
            approval: opt_json("session approval", row.get("approval"))?,
            project: project
                .map(|p| {
                    p.parse::<ProjectId>()
                        .map_err(|e| corrupt("session project id", e))
                })
                .transpose()?,
            created_at: parse_ts(row.get("created_at"))?,
            updated_at: parse_ts(row.get("updated_at"))?,
        })
    }

    async fn revisions(&self, id: PlanSessionId) -> PlannerResult<Vec<Revision>> {
        let rows = sqlx::query(
            "SELECT number, plan, critique, produced_by, model, attempts, warnings, notes, created_at \
             FROM planner_revisions WHERE session_id = ? ORDER BY number",
        )
        .bind(id.to_string())
        .fetch_all(self.db.pool())
        .await?;
        rows.iter()
            .map(|r| {
                Ok(Revision {
                    number: count("revision number", r.get("number"))?,
                    plan: json("revision plan", r.get("plan"))?,
                    critique: json("revision critique", r.get("critique"))?,
                    produced_by: json("revision producer", r.get("produced_by"))?,
                    model: r.get("model"),
                    attempts: count("revision attempts", r.get("attempts"))?,
                    warnings: json("revision warnings", r.get("warnings"))?,
                    notes: json("revision notes", r.get("notes"))?,
                    created_at: parse_ts(r.get("created_at"))?,
                })
            })
            .collect()
    }

    pub async fn session(&self, id: PlanSessionId) -> PlannerResult<PlanningSession> {
        let row = sqlx::query("SELECT * FROM planner_sessions WHERE id = ?")
            .bind(id.to_string())
            .fetch_optional(self.db.pool())
            .await?
            .ok_or_else(|| PlannerError::NotFound {
                entity: "planning session",
                id: id.to_string(),
            })?;
        let revisions = self.revisions(id).await?;
        Self::session_from_row(&row, revisions)
    }

    /// Newest first.
    pub async fn sessions_of(&self, company: CompanyId) -> PlannerResult<Vec<PlanningSession>> {
        let rows = sqlx::query(
            "SELECT * FROM planner_sessions WHERE company_id = ? ORDER BY created_at DESC, id DESC",
        )
        .bind(company.to_string())
        .fetch_all(self.db.pool())
        .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            let id: String = row.get("id");
            let id: PlanSessionId = id.parse().map_err(|e| corrupt("session id", e))?;
            let revisions = self.revisions(id).await?;
            out.push(Self::session_from_row(row, revisions)?);
        }
        Ok(out)
    }

    /// Move a session to `Drafting` for the given input and record the answers.
    pub async fn begin_draft(
        &self,
        id: PlanSessionId,
        pending: Option<&RevisionInput>,
        answers: &BTreeMap<String, String>,
        now: DateTime<Utc>,
    ) -> PlannerResult<()> {
        let pending = pending.map(serde_json::to_string).transpose()?;
        sqlx::query(
            "UPDATE planner_sessions SET status = ?, pending_input = COALESCE(?, pending_input), answers = ?, \
             failure_reason = NULL, updated_at = ? WHERE id = ?",
        )
        .bind(SessionStatus::Drafting.as_str())
        .bind(pending)
        .bind(serde_json::to_string(answers)?)
        .bind(ts(now))
        .bind(id.to_string())
        .execute(self.db.pool())
        .await?;
        Ok(())
    }

    /// Append a revision and move the session to `status`, atomically.
    pub async fn add_revision(
        &self,
        id: PlanSessionId,
        revision: &Revision,
        status: SessionStatus,
    ) -> PlannerResult<()> {
        let mut tx = aai_storage::begin_write(self.db.pool()).await?;
        sqlx::query(
            "INSERT INTO planner_revisions (session_id, number, plan, critique, produced_by, model, attempts, warnings, notes, created_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(id.to_string())
        .bind(i64::from(revision.number))
        .bind(serde_json::to_string(&revision.plan)?)
        .bind(serde_json::to_string(&revision.critique)?)
        .bind(serde_json::to_string(&revision.produced_by)?)
        .bind(&revision.model)
        .bind(i64::from(revision.attempts))
        .bind(serde_json::to_string(&revision.warnings)?)
        .bind(serde_json::to_string(&revision.notes)?)
        .bind(ts(revision.created_at))
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE planner_sessions SET status = ?, pending_input = NULL, failure_reason = NULL, updated_at = ? WHERE id = ?",
        )
        .bind(status.as_str())
        .bind(ts(revision.created_at))
        .bind(id.to_string())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn fail_session(
        &self,
        id: PlanSessionId,
        reason: &str,
        now: DateTime<Utc>,
    ) -> PlannerResult<()> {
        sqlx::query(
            "UPDATE planner_sessions SET status = ?, failure_reason = ?, updated_at = ? WHERE id = ?",
        )
        .bind(SessionStatus::Failed.as_str())
        .bind(reason)
        .bind(ts(now))
        .bind(id.to_string())
        .execute(self.db.pool())
        .await?;
        Ok(())
    }

    /// Record an approval or rejection and the status it leads to.
    pub async fn decide_session(
        &self,
        id: PlanSessionId,
        status: SessionStatus,
        approval: &ApprovalRecord,
    ) -> PlannerResult<()> {
        sqlx::query(
            "UPDATE planner_sessions SET status = ?, approval = ?, updated_at = ? WHERE id = ?",
        )
        .bind(status.as_str())
        .bind(serde_json::to_string(approval)?)
        .bind(ts(approval.at))
        .bind(id.to_string())
        .execute(self.db.pool())
        .await?;
        Ok(())
    }

    pub async fn mark_applied(
        &self,
        id: PlanSessionId,
        project: ProjectId,
        now: DateTime<Utc>,
    ) -> PlannerResult<()> {
        sqlx::query(
            "UPDATE planner_sessions SET status = ?, project_id = ?, updated_at = ? WHERE id = ?",
        )
        .bind(SessionStatus::Applied.as_str())
        .bind(project.to_string())
        .bind(ts(now))
        .bind(id.to_string())
        .execute(self.db.pool())
        .await?;
        Ok(())
    }

    // ----- applied items -----

    pub async fn applied_items(&self, scope: OriginScope) -> PlannerResult<Vec<AppliedItem>> {
        let rows = sqlx::query(
            "SELECT item_kind, item_key, created_id FROM planner_applied_items \
             WHERE scope = ? AND scope_id = ? ORDER BY created_at, item_kind, item_key",
        )
        .bind(scope.kind_str())
        .bind(scope.id_string())
        .fetch_all(self.db.pool())
        .await?;
        Ok(rows
            .iter()
            .map(|r| AppliedItem {
                kind: r.get("item_kind"),
                key: r.get("item_key"),
                created_id: r.get("created_id"),
            })
            .collect())
    }

    pub async fn record_applied(
        &self,
        scope: OriginScope,
        kind: &str,
        key: &str,
        created_id: &str,
        now: DateTime<Utc>,
    ) -> PlannerResult<()> {
        sqlx::query(
            "INSERT INTO planner_applied_items (scope, scope_id, item_kind, item_key, created_id, created_at) \
             VALUES (?, ?, ?, ?, ?, ?) \
             ON CONFLICT (scope, scope_id, item_kind, item_key) DO UPDATE SET created_id = excluded.created_id",
        )
        .bind(scope.kind_str())
        .bind(scope.id_string())
        .bind(kind)
        .bind(key)
        .bind(created_id)
        .bind(ts(now))
        .execute(self.db.pool())
        .await?;
        Ok(())
    }

    // ----- replans -----

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_replan(
        &self,
        id: ReplanId,
        request: &ReplanRequest,
        status: ReplanStatus,
        proposal: Option<&Replan>,
        warnings: &[crate::validate::ValidationIssue],
        model: Option<&str>,
        attempts: u32,
        failure_reason: Option<&str>,
        now: DateTime<Utc>,
    ) -> PlannerResult<()> {
        sqlx::query(
            "INSERT INTO planner_replans (id, company_id, task_id, status, request, proposal, fingerprint, warnings, model, attempts, failure_reason, created_at, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(id.to_string())
        .bind(request.company.to_string())
        .bind(request.task.id.to_string())
        .bind(status.as_str())
        .bind(serde_json::to_string(request)?)
        .bind(proposal.map(serde_json::to_string).transpose()?)
        .bind(proposal.map(Replan::fingerprint))
        .bind(serde_json::to_string(warnings)?)
        .bind(model)
        .bind(i64::from(attempts))
        .bind(failure_reason)
        .bind(ts(now))
        .bind(ts(now))
        .execute(self.db.pool())
        .await?;
        Ok(())
    }

    fn replan_from_row(row: &SqliteRow) -> PlannerResult<ReplanRecord> {
        let id: String = row.get("id");
        let company: String = row.get("company_id");
        let task: String = row.get("task_id");
        let status: String = row.get("status");
        Ok(ReplanRecord {
            id: id.parse().map_err(|e| corrupt("replan id", e))?,
            company: company
                .parse::<CompanyId>()
                .map_err(|e| corrupt("replan company id", e))?,
            task: task
                .parse::<TaskId>()
                .map_err(|e| corrupt("replan task id", e))?,
            status: status.parse().map_err(|e: String| corrupt("replan", e))?,
            request: json("replan request", row.get("request"))?,
            proposal: opt_json("replan proposal", row.get("proposal"))?,
            warnings: json("replan warnings", row.get("warnings"))?,
            model: row.get("model"),
            attempts: count("replan attempts", row.get("attempts"))?,
            failure_reason: row.get("failure_reason"),
            approval: opt_json("replan approval", row.get("approval"))?,
            created_at: parse_ts(row.get("created_at"))?,
            updated_at: parse_ts(row.get("updated_at"))?,
        })
    }

    pub async fn replan(&self, id: ReplanId) -> PlannerResult<ReplanRecord> {
        let row = sqlx::query("SELECT * FROM planner_replans WHERE id = ?")
            .bind(id.to_string())
            .fetch_optional(self.db.pool())
            .await?
            .ok_or_else(|| PlannerError::NotFound {
                entity: "replan",
                id: id.to_string(),
            })?;
        Self::replan_from_row(&row)
    }

    /// Oldest first.
    pub async fn replans_for(&self, task: TaskId) -> PlannerResult<Vec<ReplanRecord>> {
        let rows =
            sqlx::query("SELECT * FROM planner_replans WHERE task_id = ? ORDER BY created_at, id")
                .bind(task.to_string())
                .fetch_all(self.db.pool())
                .await?;
        rows.iter().map(Self::replan_from_row).collect()
    }

    pub async fn set_replan_status(
        &self,
        id: ReplanId,
        status: ReplanStatus,
        approval: Option<&ApprovalRecord>,
        now: DateTime<Utc>,
    ) -> PlannerResult<()> {
        let approval = approval.map(serde_json::to_string).transpose()?;
        sqlx::query(
            "UPDATE planner_replans SET status = ?, approval = COALESCE(?, approval), updated_at = ? WHERE id = ?",
        )
        .bind(status.as_str())
        .bind(approval)
        .bind(ts(now))
        .bind(id.to_string())
        .execute(self.db.pool())
        .await?;
        Ok(())
    }
}
