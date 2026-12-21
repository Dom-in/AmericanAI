//! SQL for automation health and incidents (migration `0037_automation_health.sql`).
//!
//! Statements are constants; values travel as bind parameters. Every
//! read-then-write runs in a `BEGIN IMMEDIATE` transaction so two runs of the
//! same automation finishing at once cannot both read the old streak or both
//! open the same incident.

use crate::error::{AutomationError, AutomationResult};
use crate::health::{FailureRecord, Incident, MAX_ERROR_LEN, clip, fingerprint};
use crate::ids::{IncidentId, WorkflowId, WorkflowRunId};
use aai_storage::{parse_ts, ts};
use chrono::{DateTime, Utc};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};

const UPSERT_SUCCESS: &str = "INSERT INTO automation_health (workflow_id, failure_streak, last_success_at, updated_at) VALUES (?, 0, ?, ?)
     ON CONFLICT(workflow_id) DO UPDATE SET failure_streak = 0, last_success_at = excluded.last_success_at, updated_at = excluded.updated_at";
const RESOLVE_INCIDENTS: &str =
    "UPDATE automation_incidents SET resolved_at = ? WHERE workflow_id = ? AND resolved_at IS NULL";
const UPSERT_FAILURE: &str = "INSERT INTO automation_health (workflow_id, failure_streak, last_failure_at, last_error, updated_at) VALUES (?, 1, ?, ?, ?)
     ON CONFLICT(workflow_id) DO UPDATE SET failure_streak = failure_streak + 1, last_failure_at = excluded.last_failure_at,
         last_error = excluded.last_error, updated_at = excluded.updated_at
     RETURNING failure_streak";
const UPSERT_SKIP: &str = "INSERT INTO automation_health (workflow_id, last_skip_at, last_skip_reason, updated_at) VALUES (?, ?, ?, ?)
     ON CONFLICT(workflow_id) DO UPDATE SET last_skip_at = excluded.last_skip_at, last_skip_reason = excluded.last_skip_reason,
         updated_at = excluded.updated_at";
const OPEN_INCIDENT_BY_FINGERPRINT: &str = "SELECT id, acknowledged_at FROM automation_incidents
     WHERE workflow_id = ? AND fingerprint = ? AND resolved_at IS NULL";
const BUMP_INCIDENT: &str = "UPDATE automation_incidents SET occurrences = occurrences + 1, last_seen_at = ?, last_error = ?, last_run_id = ?
     WHERE id = ?";
const INSERT_INCIDENT: &str = "INSERT INTO automation_incidents
     (id, workflow_id, fingerprint, signature, failed_step, last_error, occurrences, first_seen_at, last_seen_at, last_run_id)
     VALUES (?, ?, ?, ?, ?, ?, 1, ?, ?, ?)";
const INCIDENT_COLS: &str = "id, workflow_id, fingerprint, signature, failed_step, last_error, occurrences, occurrences_at_ack, \
     first_seen_at, last_seen_at, last_run_id, acknowledged_at, acknowledged_by, resolved_at";
const SELECT_HEALTH: &str = "SELECT workflow_id, failure_streak, last_success_at, last_failure_at, last_error, last_skip_at, last_skip_reason
     FROM automation_health WHERE workflow_id = ?";
const SELECT_ALL_HEALTH: &str = "SELECT workflow_id, failure_streak, last_success_at, last_failure_at, last_error, last_skip_at, last_skip_reason
     FROM automation_health";
const ACKNOWLEDGE: &str = "UPDATE automation_incidents SET acknowledged_at = ?, acknowledged_by = ?, occurrences_at_ack = occurrences
     WHERE id = ? AND resolved_at IS NULL";

/// One `automation_health` row.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct HealthRow {
    pub failure_streak: u32,
    pub last_success_at: Option<DateTime<Utc>>,
    pub last_failure_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub last_skip_at: Option<DateTime<Utc>>,
    pub last_skip_reason: Option<String>,
}

/// A stored error as it may be shown: rows written before errors were
/// redacted on the way in are redacted on the way out.
fn redacted(stored: Option<String>) -> Option<String> {
    stored.map(|e| aai_security::redact(&e))
}

fn small(n: i64) -> u32 {
    u32::try_from(n).unwrap_or(if n < 0 { 0 } else { u32::MAX })
}

fn opt_ts(s: Option<String>) -> AutomationResult<Option<DateTime<Utc>>> {
    Ok(s.as_deref().map(parse_ts).transpose()?)
}

fn parse_id<T: std::str::FromStr>(what: &str, s: &str) -> AutomationResult<T> {
    s.parse()
        .map_err(|_| AutomationError::Corrupt(format!("{what} {s}")))
}

fn health_from_row(r: &SqliteRow) -> AutomationResult<(WorkflowId, HealthRow)> {
    Ok((
        parse_id("workflow id", r.get("workflow_id"))?,
        HealthRow {
            failure_streak: small(r.get("failure_streak")),
            last_success_at: opt_ts(r.get("last_success_at"))?,
            last_failure_at: opt_ts(r.get("last_failure_at"))?,
            last_error: redacted(r.get("last_error")),
            last_skip_at: opt_ts(r.get("last_skip_at"))?,
            last_skip_reason: r.get("last_skip_reason"),
        },
    ))
}

fn incident_from_row(r: &SqliteRow) -> AutomationResult<Incident> {
    let occurrences = small(r.get("occurrences"));
    let at_ack: Option<i64> = r.get("occurrences_at_ack");
    let last_run: Option<String> = r.get("last_run_id");
    Ok(Incident {
        id: parse_id("incident id", r.get("id"))?,
        workflow_id: parse_id("workflow id", r.get("workflow_id"))?,
        fingerprint: r.get("fingerprint"),
        signature: aai_security::redact(r.get("signature")),
        failed_step: r.get("failed_step"),
        last_error: aai_security::redact(r.get("last_error")),
        occurrences,
        first_seen_at: parse_ts(r.get("first_seen_at"))?,
        last_seen_at: parse_ts(r.get("last_seen_at"))?,
        last_run_id: last_run
            .as_deref()
            .map(|s| parse_id::<WorkflowRunId>("run id", s))
            .transpose()?,
        acknowledged_at: opt_ts(r.get("acknowledged_at"))?,
        acknowledged_by: r.get("acknowledged_by"),
        occurrences_since_ack: at_ack.map_or(0, |a| occurrences.saturating_sub(small(a))),
        resolved_at: opt_ts(r.get("resolved_at"))?,
    })
}

#[derive(Clone)]
pub(crate) struct HealthStore {
    pool: SqlitePool,
}

impl HealthStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// A run succeeded: reset the streak and resolve open incidents.
    pub async fn record_success(&self, wf: WorkflowId, at: DateTime<Utc>) -> AutomationResult<()> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query(UPSERT_SUCCESS)
            .bind(wf.to_string())
            .bind(ts(at))
            .bind(ts(at))
            .execute(&mut *tx)
            .await?;
        sqlx::query(RESOLVE_INCIDENTS)
            .bind(ts(at))
            .bind(wf.to_string())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// A run failed: extend the streak and add the failure to its incident,
    /// opening one when no open incident has the same fingerprint.
    pub async fn record_failure(
        &self,
        wf: WorkflowId,
        run: WorkflowRunId,
        step: Option<&str>,
        error: &str,
        at: DateTime<Utc>,
    ) -> AutomationResult<FailureRecord> {
        // Redact before clipping, so a key cut in half still matches.
        let error = clip(&aai_security::redact(error), MAX_ERROR_LEN);
        let (fp, signature) = fingerprint(step, &error);
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let streak: i64 = sqlx::query(UPSERT_FAILURE)
            .bind(wf.to_string())
            .bind(ts(at))
            .bind(&error)
            .bind(ts(at))
            .fetch_one(&mut *tx)
            .await?
            .get("failure_streak");
        let open = sqlx::query(OPEN_INCIDENT_BY_FINGERPRINT)
            .bind(wf.to_string())
            .bind(&fp)
            .fetch_optional(&mut *tx)
            .await?;
        let record = match open {
            Some(row) => {
                let id: String = row.get("id");
                let acknowledged: Option<String> = row.get("acknowledged_at");
                sqlx::query(BUMP_INCIDENT)
                    .bind(ts(at))
                    .bind(&error)
                    .bind(run.to_string())
                    .bind(&id)
                    .execute(&mut *tx)
                    .await?;
                FailureRecord {
                    failure_streak: small(streak),
                    incident_id: parse_id("incident id", &id)?,
                    incident_new: false,
                    incident_acknowledged: acknowledged.is_some(),
                }
            }
            None => {
                let id = IncidentId::new();
                sqlx::query(INSERT_INCIDENT)
                    .bind(id.to_string())
                    .bind(wf.to_string())
                    .bind(&fp)
                    .bind(&signature)
                    .bind(step)
                    .bind(&error)
                    .bind(ts(at))
                    .bind(ts(at))
                    .bind(run.to_string())
                    .execute(&mut *tx)
                    .await?;
                FailureRecord {
                    failure_streak: small(streak),
                    incident_id: id,
                    incident_new: true,
                    incident_acknowledged: false,
                }
            }
        };
        tx.commit().await?;
        Ok(record)
    }

    /// A trigger was held instead of starting a run.
    pub async fn record_skip(
        &self,
        wf: WorkflowId,
        reason: &str,
        at: DateTime<Utc>,
    ) -> AutomationResult<()> {
        sqlx::query(UPSERT_SKIP)
            .bind(wf.to_string())
            .bind(ts(at))
            .bind(clip(reason, MAX_ERROR_LEN))
            .bind(ts(at))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn health(&self, wf: WorkflowId) -> AutomationResult<Option<HealthRow>> {
        let row = sqlx::query(SELECT_HEALTH)
            .bind(wf.to_string())
            .fetch_optional(&self.pool)
            .await?;
        Ok(row
            .as_ref()
            .map(health_from_row)
            .transpose()?
            .map(|(_, h)| h))
    }

    pub async fn all_health(&self) -> AutomationResult<Vec<(WorkflowId, HealthRow)>> {
        sqlx::query(SELECT_ALL_HEALTH)
            .fetch_all(&self.pool)
            .await?
            .iter()
            .map(health_from_row)
            .collect()
    }

    /// Incidents, most recently seen first. `workflow: None` lists every
    /// automation's; `open_only` leaves out resolved ones.
    pub async fn incidents(
        &self,
        workflow: Option<WorkflowId>,
        open_only: bool,
        limit: u32,
    ) -> AutomationResult<Vec<Incident>> {
        let sql = match (workflow.is_some(), open_only) {
            (true, true) => INCIDENTS_OF_OPEN,
            (true, false) => INCIDENTS_OF_ALL,
            (false, true) => INCIDENTS_OPEN,
            (false, false) => INCIDENTS_ALL,
        };
        let mut q = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {INCIDENT_COLS} FROM automation_incidents {sql} ORDER BY last_seen_at DESC, id LIMIT ?"
        )));
        if let Some(wf) = workflow {
            q = q.bind(wf.to_string());
        }
        q.bind(i64::from(limit.clamp(1, 500)))
            .fetch_all(&self.pool)
            .await?
            .iter()
            .map(incident_from_row)
            .collect()
    }

    pub async fn incident(&self, id: IncidentId) -> AutomationResult<Option<Incident>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {INCIDENT_COLS} FROM automation_incidents WHERE id = ?"
        )))
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(incident_from_row).transpose()
    }

    /// Mark an open incident acknowledged. False when it is resolved or missing.
    pub async fn acknowledge(
        &self,
        id: IncidentId,
        by: &str,
        at: DateTime<Utc>,
    ) -> AutomationResult<bool> {
        let r = sqlx::query(ACKNOWLEDGE)
            .bind(ts(at))
            .bind(by)
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }
}

const INCIDENTS_OF_OPEN: &str = "WHERE workflow_id = ? AND resolved_at IS NULL";
const INCIDENTS_OF_ALL: &str = "WHERE workflow_id = ?";
const INCIDENTS_OPEN: &str = "WHERE resolved_at IS NULL";
const INCIDENTS_ALL: &str = "";
