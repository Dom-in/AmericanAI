//! Employee presence: what each employee is doing right now, as shown in the UI.

use super::{CommsEvent, CommsService, parse_id, parse_opt_ts};
use crate::error::{CommsError, CommsResult};
use aai_core::id::EmployeeId;
use aai_storage::{parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use sqlx::sqlite::SqliteRow;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PresenceStatus {
    Online,
    /// Actively executing a task.
    Working,
    Away,
    #[default]
    Offline,
}

impl PresenceStatus {
    fn as_str(&self) -> &'static str {
        match self {
            Self::Online => "online",
            Self::Working => "working",
            Self::Away => "away",
            Self::Offline => "offline",
        }
    }

    fn parse(s: &str) -> CommsResult<Self> {
        Ok(match s {
            "online" => Self::Online,
            "working" => Self::Working,
            "away" => Self::Away,
            "offline" => Self::Offline,
            other => return Err(CommsError::corrupt(format!("presence status {other:?}"))),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Presence {
    pub employee_id: EmployeeId,
    pub status: PresenceStatus,
    /// Free-form status line, e.g. "Reviewing PR 12".
    pub status_text: String,
    /// Last time the employee was not offline. `None` if never seen.
    pub last_seen_at: Option<DateTime<Utc>>,
    /// When the status last changed. `None` for an employee never recorded.
    pub updated_at: Option<DateTime<Utc>>,
}

const MAX_STATUS_CHARS: usize = 200;
const COLS: &str = "employee_id, status, status_text, last_seen_at, updated_at";

impl CommsService {
    /// Record an employee's status. Any status other than offline also
    /// refreshes `last_seen_at`; going offline preserves it.
    pub async fn set_presence(
        &self,
        employee: EmployeeId,
        status: PresenceStatus,
        status_text: &str,
    ) -> CommsResult<Presence> {
        let text = status_text.trim();
        if text.chars().count() > MAX_STATUS_CHARS {
            return Err(CommsError::invalid(format!(
                "status text is longer than {MAX_STATUS_CHARS} characters"
            )));
        }
        let now = ts(self.now());
        let seen = (status != PresenceStatus::Offline).then(|| now.clone());
        sqlx::query(
            "INSERT INTO comms_presence (employee_id, status, status_text, last_seen_at, updated_at) VALUES (?, ?, ?, ?, ?)
             ON CONFLICT (employee_id) DO UPDATE SET
                 status = excluded.status,
                 status_text = excluded.status_text,
                 last_seen_at = COALESCE(excluded.last_seen_at, comms_presence.last_seen_at),
                 updated_at = excluded.updated_at",
        )
        .bind(employee.to_string())
        .bind(status.as_str())
        .bind(text)
        .bind(seen)
        .bind(&now)
        .execute(self.pool())
        .await?;
        let presence = self.presence(employee).await?;
        self.emit(CommsEvent::PresenceChanged(presence.clone()));
        Ok(presence)
    }

    /// Refresh `last_seen_at` without changing the status (activity heartbeat).
    /// An employee with no recorded presence becomes online.
    pub async fn touch_presence(&self, employee: EmployeeId) -> CommsResult<Presence> {
        let now = ts(self.now());
        sqlx::query(
            "INSERT INTO comms_presence (employee_id, status, status_text, last_seen_at, updated_at) VALUES (?, 'online', '', ?, ?)
             ON CONFLICT (employee_id) DO UPDATE SET last_seen_at = excluded.last_seen_at",
        )
        .bind(employee.to_string())
        .bind(&now)
        .bind(&now)
        .execute(self.pool())
        .await?;
        self.presence(employee).await
    }

    /// Current presence. An employee never recorded is offline and never seen.
    pub async fn presence(&self, employee: EmployeeId) -> CommsResult<Presence> {
        let sql = format!("SELECT {COLS} FROM comms_presence WHERE employee_id = ?");
        let row = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(employee.to_string())
            .fetch_optional(self.pool())
            .await?;
        match row {
            Some(r) => presence_from_row(&r),
            None => Ok(Presence {
                employee_id: employee,
                status: PresenceStatus::Offline,
                status_text: String::new(),
                last_seen_at: None,
                updated_at: None,
            }),
        }
    }

    /// Every recorded presence, most recently seen first.
    pub async fn list_presence(&self) -> CommsResult<Vec<Presence>> {
        let sql =
            format!("SELECT {COLS} FROM comms_presence ORDER BY last_seen_at DESC, employee_id");
        let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
            .fetch_all(self.pool())
            .await?;
        rows.iter().map(presence_from_row).collect()
    }
}

fn presence_from_row(r: &SqliteRow) -> CommsResult<Presence> {
    let id: String = r.get("employee_id");
    Ok(Presence {
        employee_id: parse_id("employee id", &id)?,
        status: PresenceStatus::parse(r.get("status"))?,
        status_text: r.get("status_text"),
        last_seen_at: parse_opt_ts(r.get("last_seen_at"))?,
        updated_at: Some(parse_ts(r.get("updated_at"))?),
    })
}
