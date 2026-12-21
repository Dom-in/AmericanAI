//! `bridge_requests`: the tasks a main computer sent here.

use super::*;
use aai_bridge::protocol::LeaseId;
use aai_core::id::TaskId;
use aai_storage::sqlx::{self, Row, SqlitePool, sqlite::SqliteRow};
use std::str::FromStr;

/// How many finished ones the page shows.
const RECENT: i64 = 5;
/// After this many questions in an hour the owner is not notified of more.
const TELL_PER_HOUR: i64 = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestState {
    /// Waits for the owner of this computer.
    Asking,
    Running,
    Done,
    Failed,
    /// The owner said no, or nobody answered.
    Refused,
    /// Taken back or stopped, on either side.
    Stopped,
}

impl RequestState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Asking => "asking",
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Refused => "refused",
            Self::Stopped => "stopped",
        }
    }

    fn parse(s: &str) -> CoreResult<Self> {
        [
            Self::Asking,
            Self::Running,
            Self::Done,
            Self::Failed,
            Self::Refused,
            Self::Stopped,
        ]
        .into_iter()
        .find(|v| v.as_str() == s)
        .ok_or_else(|| CoreError::Internal(format!("unknown request state {s:?}")))
    }

    pub fn is_over(self) -> bool {
        !matches!(self, Self::Asking | Self::Running)
    }
}

/// One task from the main computer.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WorkRequest {
    pub id: LeaseId,
    pub device_id: DeviceId,
    pub device_name: String,
    pub title: String,
    pub body: String,
    pub state: RequestState,
    pub by_allowance: bool,
    /// The task here, once it was started.
    pub task_id: Option<TaskId>,
    pub detail: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Clone)]
pub(in crate::bridge) struct Requests(SqlitePool);

fn internal(e: impl std::fmt::Display) -> CoreError {
    CoreError::Internal(format!("tasks from a linked computer: {e}"))
}

fn read<T: FromStr>(text: &str) -> CoreResult<T>
where
    T::Err: std::fmt::Display,
{
    text.parse().map_err(internal)
}

fn from_row(row: &SqliteRow) -> CoreResult<WorkRequest> {
    let text = |c: &str| row.try_get::<String, _>(c).map_err(internal);
    let maybe = |c: &str| row.try_get::<Option<String>, _>(c).map_err(internal);
    Ok(WorkRequest {
        id: read(&text("lease_id")?)?,
        device_id: read(&text("device_id")?)?,
        device_name: text("device_name")?,
        title: text("title")?,
        body: text("body")?,
        state: RequestState::parse(&text("state")?)?,
        by_allowance: row.try_get("by_allowance").map_err(internal)?,
        task_id: maybe("task_id")?.as_deref().map(read).transpose()?,
        detail: maybe("detail")?,
        created_at: DateTime::parse_from_rfc3339(&text("created_at")?)
            .map_err(internal)?
            .with_timezone(&Utc),
    })
}

impl Requests {
    pub(in crate::bridge) fn new(db: &Db) -> Self {
        Self(db.pool().clone())
    }

    pub(super) async fn get(&self, id: LeaseId) -> CoreResult<Option<WorkRequest>> {
        sqlx::query("SELECT * FROM bridge_requests WHERE lease_id = ?")
            .bind(id.to_string())
            .fetch_optional(&self.0)
            .await
            .map_err(internal)?
            .as_ref()
            .map(from_row)
            .transpose()
    }

    pub(super) async fn insert(&self, r: &WorkRequest) -> CoreResult<()> {
        sqlx::query(
            "INSERT INTO bridge_requests (lease_id, device_id, device_name, title, body, state, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(r.id.to_string())
        .bind(r.device_id.to_string())
        .bind(&r.device_name)
        .bind(&r.title)
        .bind(&r.body)
        .bind(r.state.as_str())
        .bind(r.created_at.to_rfc3339())
        .execute(&self.0)
        .await
        .map_err(internal)?;
        Ok(())
    }

    /// Those not over yet, oldest first.
    pub(in crate::bridge) async fn open(&self) -> CoreResult<Vec<WorkRequest>> {
        let rows = sqlx::query(
            "SELECT * FROM bridge_requests WHERE state IN ('asking', 'running')
             ORDER BY created_at, rowid",
        )
        .fetch_all(&self.0)
        .await
        .map_err(internal)?;
        rows.iter().map(from_row).collect()
    }

    /// The last ones that are over, newest first.
    pub(in crate::bridge) async fn recent(&self) -> CoreResult<Vec<WorkRequest>> {
        let rows = sqlx::query(
            "SELECT * FROM bridge_requests WHERE state NOT IN ('asking', 'running')
             ORDER BY created_at DESC, rowid DESC LIMIT ?",
        )
        .bind(RECENT)
        .fetch_all(&self.0)
        .await
        .map_err(internal)?;
        rows.iter().map(from_row).collect()
    }

    /// Whether the owner is notified of this question. Not while an earlier
    /// one is open, because the page shows them together, and not without
    /// end: the main computer could ask and take back again and again.
    pub(super) async fn is_worth_telling(&self, id: LeaseId) -> CoreResult<bool> {
        let hour_ago = (Utc::now() - chrono::Duration::hours(1)).to_rfc3339();
        let (open, asked): (i64, i64) = sqlx::query_as(
            "SELECT COUNT(CASE WHEN state = 'asking' THEN 1 END),
                    COUNT(CASE WHEN by_allowance = 0 AND created_at > ? THEN 1 END)
             FROM bridge_requests
             WHERE rowid < (SELECT rowid FROM bridge_requests WHERE lease_id = ?)",
        )
        .bind(hour_ago)
        .bind(id.to_string())
        .fetch_one(&self.0)
        .await
        .map_err(internal)?;
        Ok(open == 0 && asked < TELL_PER_HOUR)
    }

    /// Asking to running, once. False: it was answered or taken back already.
    pub(super) async fn start(&self, id: LeaseId, by_allowance: bool) -> CoreResult<bool> {
        let done = sqlx::query(
            "UPDATE bridge_requests SET state = 'running', by_allowance = ?, decided_at = ?
             WHERE lease_id = ? AND state = 'asking'",
        )
        .bind(by_allowance)
        .bind(Utc::now().to_rfc3339())
        .bind(id.to_string())
        .execute(&self.0)
        .await
        .map_err(internal)?;
        Ok(done.rows_affected() == 1)
    }

    pub(super) async fn set_task(&self, id: LeaseId, task: TaskId) -> CoreResult<()> {
        sqlx::query("UPDATE bridge_requests SET task_id = ? WHERE lease_id = ?")
            .bind(task.to_string())
            .bind(id.to_string())
            .execute(&self.0)
            .await
            .map_err(internal)?;
        Ok(())
    }

    /// Bring it to an end, once: what ended it first stays.
    pub(super) async fn end(
        &self,
        id: LeaseId,
        state: RequestState,
        detail: Option<&str>,
    ) -> CoreResult<bool> {
        let now = Utc::now().to_rfc3339();
        let done = sqlx::query(
            "UPDATE bridge_requests
             SET state = ?, detail = ?, ended_at = ?, decided_at = COALESCE(decided_at, ?)
             WHERE lease_id = ? AND state IN ('asking', 'running')",
        )
        .bind(state.as_str())
        .bind(detail)
        .bind(&now)
        .bind(&now)
        .bind(id.to_string())
        .execute(&self.0)
        .await
        .map_err(internal)?;
        Ok(done.rows_affected() == 1)
    }
}
