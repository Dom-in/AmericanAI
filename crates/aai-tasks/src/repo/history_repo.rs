use super::{parse_enum, parse_id};
use crate::actor::Origin;
use crate::history::{AttributedHistoryEntry, NewHistoryEntry, StatusHistoryEntry};
use crate::status::TaskStatus;
use aai_core::id::{CompanyId, ProjectId, TaskId};
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use sqlx::{Row, SqliteConnection, SqlitePool};

/// The append-only record of status changes, plus read-only access to the
/// durable event log for task timelines.
#[derive(Clone)]
pub struct HistoryRepo {
    pool: SqlitePool,
}

/// A row of the durable `events` table that mentions a task.
#[derive(Debug, Clone, PartialEq)]
pub struct LoggedEvent {
    pub kind: String,
    pub at: DateTime<Utc>,
    pub summary: String,
    pub payload: serde_json::Value,
}

const COLS: &str = "seq, task_id, company_id, from_status, to_status, at, actor, reason, cause, failure_category, origin";

/// Append one entry on the given connection (so it can share a transaction
/// with the task update it describes).
pub(crate) async fn insert_history(
    conn: &mut SqliteConnection,
    e: &NewHistoryEntry,
) -> Result<(), StorageError> {
    sqlx::query(
        "INSERT INTO task_status_history
         (task_id, company_id, from_status, to_status, at, actor, reason, cause, failure_category, origin)
         VALUES (?,?,?,?,?,?,?,?,?,?)",
    )
    .bind(e.task.to_string())
    .bind(e.company.to_string())
    .bind(e.from.map(|s| s.as_str()))
    .bind(e.to.as_str())
    .bind(ts(e.at))
    .bind(serde_json::to_string(&e.actor)?)
    .bind(&e.reason)
    .bind(e.cause)
    .bind(e.failure_category.map(|c| c.as_str()))
    .bind(e.origin.as_ref().map(Origin::as_str))
    .execute(&mut *conn)
    .await?;
    Ok(())
}

impl HistoryRepo {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// A task's status changes, oldest first.
    pub async fn for_task(&self, task: TaskId) -> Result<Vec<StatusHistoryEntry>, StorageError> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM task_status_history WHERE task_id = ? ORDER BY seq"
        )))
        .bind(task.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(from_row).collect()
    }

    /// A task's status changes with their origins, oldest first.
    pub async fn for_task_with_origin(
        &self,
        task: TaskId,
    ) -> Result<Vec<AttributedHistoryEntry>, StorageError> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM task_status_history WHERE task_id = ? ORDER BY seq"
        )))
        .bind(task.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| {
                Ok(AttributedHistoryEntry {
                    entry: from_row(r)?,
                    origin: origin_from_row(r)?,
                })
            })
            .collect()
    }

    /// A company's status changes with `from <= at < to`, oldest first.
    pub async fn for_company_between(
        &self,
        company: CompanyId,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> Result<Vec<StatusHistoryEntry>, StorageError> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM task_status_history
             WHERE company_id = ? AND at >= ? AND at < ? ORDER BY seq"
        )))
        .bind(company.to_string())
        .bind(ts(from))
        .bind(ts(to))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(from_row).collect()
    }

    /// The most recent status changes among a project's tasks, newest first.
    pub async fn recent_for_project(
        &self,
        project: ProjectId,
        limit: i64,
    ) -> Result<Vec<StatusHistoryEntry>, StorageError> {
        let rows = sqlx::query(
            "SELECT h.seq, h.task_id, h.company_id, h.from_status, h.to_status, h.at, h.actor,
                    h.reason, h.cause, h.failure_category
             FROM task_status_history h JOIN tasks t ON t.id = h.task_id
             WHERE t.project_id = ? ORDER BY h.seq DESC LIMIT ?",
        )
        .bind(project.to_string())
        .bind(limit.clamp(1, 1000))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(from_row).collect()
    }

    /// Rows of the durable event log whose payload names this task, newest
    /// first. Read-only; the log belongs to the storage layer. Rows whose
    /// payload is not valid JSON are skipped by the guard, not reported as errors.
    pub async fn logged_events_for_task(
        &self,
        task: TaskId,
        limit: i64,
    ) -> Result<Vec<LoggedEvent>, StorageError> {
        // The CASE expression must stay identical to idx_events_payload_task.
        let rows = sqlx::query(
            "SELECT kind, at, summary, payload FROM events
             WHERE (CASE WHEN json_valid(payload) THEN json_extract(payload, '$.task_id') END) = ?
             ORDER BY at DESC, id DESC LIMIT ?",
        )
        .bind(task.to_string())
        .bind(limit.clamp(1, 10_000))
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| {
                Ok(LoggedEvent {
                    kind: r.get("kind"),
                    at: parse_ts(r.get("at"))?,
                    summary: r.get("summary"),
                    payload: serde_json::from_str(r.get("payload"))?,
                })
            })
            .collect()
    }
}

fn from_row(r: &sqlx::sqlite::SqliteRow) -> Result<StatusHistoryEntry, StorageError> {
    Ok(StatusHistoryEntry {
        seq: r.get("seq"),
        task: parse_id(r.get("task_id"), "task")?,
        company: parse_id(r.get("company_id"), "company")?,
        from: r
            .get::<Option<String>, _>("from_status")
            .map(|s| parse_enum::<TaskStatus>(&s))
            .transpose()?,
        to: parse_enum(r.get("to_status"))?,
        at: parse_ts(r.get("at"))?,
        actor: serde_json::from_str(r.get("actor"))?,
        reason: r.get("reason"),
        cause: r.get("cause"),
        failure_category: r
            .get::<Option<String>, _>("failure_category")
            .map(|s| parse_enum(&s))
            .transpose()?,
    })
}

/// The `origin` column. A value that is no longer a valid origin is reported
/// as corruption rather than silently dropped.
fn origin_from_row(r: &sqlx::sqlite::SqliteRow) -> Result<Option<Origin>, StorageError> {
    r.get::<Option<String>, _>("origin")
        .map(|o| {
            Origin::new(o.clone())
                .map_err(|_| StorageError::Corrupt(format!("task history origin {o:?}")))
        })
        .transpose()
}
