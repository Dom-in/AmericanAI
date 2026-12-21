//! Handing a task to a paired device, and doing such a task on the device.
//!
//! **On the owner's installation** (the Bridge hub), [`RemoteWork::offload`]
//! gives an assigned task that has not started to a paired device that runs
//! its own AmericanAI worker. It becomes a leased Bridge task; the
//! organisation task is `InProgress` while the device has it, which keeps the
//! local [`crate::Worker`] away from it (the worker only starts assigned
//! tasks and resumes tasks with a local run). What comes back goes through
//! the normal gates:
//!
//! * a **completed** result is recorded and the task goes to `Reviewing`,
//!   whatever its acceptance criteria: a device saying "done" is never
//!   completion, a person (or verification) decides;
//! * a **failed** result fails the task, with the device's reason;
//! * a lease that ends without a result (expired because the device went
//!   away, declined, released, revoked, or taken back by the emergency stop),
//!   or a result the device cancelled, **returns** the task to `Assigned`, so
//!   the local worker can do it.
//!
//! The task moves first and the hand-over is closed after it. Whoever reads
//! that a hand-over ended finds the task where it belongs, and when the app
//! ends in between, the hand-over is still open and [`RemoteWork::reconcile`]
//! closes it at the next start.
//!
//! The device is given only the task's own context ([`RemoteTaskPayload`]):
//! title, description, acceptance criteria, kind, and the assigned
//! employee's name, title and role instructions. No ids of the organisation,
//! no paths, no workspace, no files, no account or credential.
//!
//! **On the device**, [`RemoteTaskExecutor`] is the Bridge `TaskExecutor`. It
//! runs the task as an agent run of the device's own engine, on the device's
//! own models, with **no tools at all**: a peer cannot make the device touch
//! its file system, run programs or use anything but its models. It stops
//! when the hub takes the lease back and while the device's own emergency
//! stop is engaged, and declines offers it has no model for.

use crate::dispatch::EmployeeDirectory;
use aai_bridge::hub::BridgeHub;
use aai_core::id::{DeviceId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_runtime::RunStore;
use aai_tasks::TaskService;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use sqlx::sqlite::SqlitePool;
use std::str::FromStr;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

mod device;
mod hub;
mod settle;

pub use device::{REMOTE_WORK_EMPLOYEE, RemoteTaskExecutor};

/// `kind` of a [`RemoteTaskPayload`].
pub const REMOTE_TASK_KIND: &str = "aai.task.v1";

/// Everything a device is told about a task it is given.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RemoteTaskPayload {
    pub kind: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub acceptance_criteria: Vec<String>,
    /// Suitability label such as `rust_development`.
    #[serde(default)]
    pub task_kind: Option<String>,
    pub employee: RemoteEmployee,
}

/// Who the work is done as: the assigned employee's public profile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RemoteEmployee {
    pub name: String,
    pub title: String,
    #[serde(default)]
    pub instructions: String,
}

impl RemoteTaskPayload {
    /// The objective the agent works to: the task as written, with its criteria.
    pub fn objective(&self) -> String {
        let mut s = self.title.clone();
        if !self.description.trim().is_empty() {
            s.push_str("\n\n");
            s.push_str(self.description.trim());
        }
        if !self.acceptance_criteria.is_empty() {
            s.push_str("\n\nAcceptance criteria:\n");
            for (i, c) in self.acceptance_criteria.iter().enumerate() {
                s.push_str(&format!("{}. {c}\n", i + 1));
            }
        }
        s
    }
}

#[derive(Debug, Clone, Copy)]
pub struct RemoteWorkConfig {
    /// Lease renewal window; the device renews it with every heartbeat.
    pub lease_ttl: Duration,
    /// After `lease_ttl` without renewal, how much longer before the task
    /// comes back.
    pub grace: Duration,
    /// Longest result text taken from a device.
    pub max_result_chars: usize,
}

impl Default for RemoteWorkConfig {
    fn default() -> Self {
        Self {
            lease_ttl: Duration::from_secs(60),
            grace: Duration::from_secs(30),
            max_result_chars: 20_000,
        }
    }
}

/// Where a hand-over stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OffloadState {
    /// The device has the task.
    Running,
    /// The device finished; the result awaits review.
    Reviewing,
    /// The device reported failure; the task failed.
    Failed,
    /// It came back without a result; the task is assigned again.
    Returned,
    /// The owner took it back.
    Recalled,
}

impl OffloadState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Reviewing => "reviewing",
            Self::Failed => "failed",
            Self::Returned => "returned",
            Self::Recalled => "recalled",
        }
    }

    fn parse(s: &str) -> CoreResult<Self> {
        Ok(match s {
            "running" => Self::Running,
            "reviewing" => Self::Reviewing,
            "failed" => Self::Failed,
            "returned" => Self::Returned,
            "recalled" => Self::Recalled,
            other => {
                return Err(CoreError::Internal(format!(
                    "unknown hand-over state {other:?}"
                )));
            }
        })
    }
}

/// One hand-over of a task to a device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Offload {
    /// The Bridge task it became (a fresh id per hand-over).
    pub bridge_task_id: TaskId,
    pub task_id: TaskId,
    pub device_id: DeviceId,
    pub device_name: String,
    pub state: OffloadState,
    /// Why it ended, for the owner.
    pub detail: Option<String>,
    pub created_at: DateTime<Utc>,
    pub settled_at: Option<DateTime<Utc>>,
}

fn internal(e: impl std::fmt::Display) -> CoreError {
    CoreError::Internal(e.to_string())
}

fn parse_id<T: FromStr>(s: &str) -> CoreResult<T>
where
    T::Err: std::fmt::Display,
{
    s.parse().map_err(internal)
}

fn parse_time(s: &str) -> CoreResult<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .map(|t| t.with_timezone(&Utc))
        .map_err(internal)
}

fn offload_from_row(row: &sqlx::sqlite::SqliteRow) -> CoreResult<Offload> {
    let get = |c: &str| row.try_get::<String, _>(c).map_err(internal);
    let opt = |c: &str| row.try_get::<Option<String>, _>(c).map_err(internal);
    Ok(Offload {
        bridge_task_id: parse_id(&get("bridge_task_id")?)?,
        task_id: parse_id(&get("task_id")?)?,
        device_id: parse_id(&get("device_id")?)?,
        device_name: get("device_name")?,
        state: OffloadState::parse(&get("state")?)?,
        detail: opt("detail")?,
        created_at: parse_time(&get("created_at")?)?,
        settled_at: opt("settled_at")?.as_deref().map(parse_time).transpose()?,
    })
}

const OFFLOAD_COLS: &str =
    "bridge_task_id, task_id, device_id, device_name, state, detail, created_at, settled_at";

/// Keep what a peer wrote readable and bounded: no control characters but
/// line breaks and tabs.
fn clean(text: &str, max_chars: usize) -> String {
    text.chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .take(max_chars)
        .collect()
}

/// The owner's side: hands tasks to paired devices and settles what comes
/// back. See the module documentation.
#[derive(Clone)]
pub struct RemoteWork {
    hub: BridgeHub,
    tasks: TaskService,
    runs: RunStore,
    directory: Arc<dyn EmployeeDirectory>,
    pool: SqlitePool,
    emergency_stop: Arc<AtomicBool>,
    /// Held while a hand-over begins or ends. Both write the task and the
    /// hand-over, and nobody else here may act between the two.
    moving: Arc<tokio::sync::Mutex<()>>,
    cfg: RemoteWorkConfig,
}
