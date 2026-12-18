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
use aai_bridge::BridgeError;
use aai_bridge::app::{LeasedTask, TaskContext, TaskExecutor};
use aai_bridge::hub::{BridgeHub, HubEvent};
use aai_bridge::lease::{BridgeTaskState, DisconnectPolicy, LeaseState, TaskSpec};
use aai_bridge::peers::PeerStatus;
use aai_bridge::protocol::{LeaseOffer, TaskOutcome, TaskOutcomeStatus};
use aai_core::id::{DeviceId, EmployeeId, RunId, TaskId};
use aai_core::{CoreError, CoreResult, EventBus};
use aai_runtime::{
    AgentIdentity, AgentStatus, Engine, EngineConfig, ModelClient, ModelNeeds, NoTools, Run,
    RunStore, StartRun,
};
use aai_tasks::{
    Actor, FailureCategory, FailureInfo, Origin, TaskResult, TaskService, TaskStatus, Transition,
};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::Row;
use sqlx::sqlite::SqlitePool;
use std::collections::HashMap;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;
use uuid::Uuid;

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
    cfg: RemoteWorkConfig,
}

impl RemoteWork {
    /// `runs` is the local engine's run store (to keep a task with a local
    /// run from being handed out); `emergency_stop` is the application's flag.
    pub fn new(
        hub: BridgeHub,
        tasks: TaskService,
        runs: RunStore,
        directory: Arc<dyn EmployeeDirectory>,
        db: &aai_storage::Db,
        emergency_stop: Arc<AtomicBool>,
    ) -> Self {
        Self {
            hub,
            tasks,
            runs,
            directory,
            pool: db.pool().clone(),
            emergency_stop,
            cfg: RemoteWorkConfig::default(),
        }
    }

    pub fn with_config(mut self, cfg: RemoteWorkConfig) -> Self {
        self.cfg = cfg;
        self
    }

    /// Task changes made here read "the system, for paired device X".
    fn tasks_for(&self, device: DeviceId) -> TaskService {
        let origin =
            Origin::new(format!("bridge_device:{device}")).unwrap_or_else(|_| Origin::worker());
        self.tasks.acting_with_origin(Actor::System, origin)
    }

    /// Give an assigned task that has not started to a paired device.
    ///
    /// Refused while the emergency stop is engaged, for a task that is not
    /// `Assigned`, has a local run, or is already with a device, and for a
    /// device that is revoked, offline or does not grant `run_tasks`.
    pub async fn offload(&self, task_id: TaskId, device: DeviceId) -> CoreResult<Offload> {
        if self.emergency_stop.load(Ordering::SeqCst) || self.hub.is_halted() {
            return Err(CoreError::PermissionDenied(
                "emergency stop is engaged".into(),
            ));
        }
        let task = self.tasks.get_task(task_id).await?;
        if task.status != TaskStatus::Assigned {
            return Err(CoreError::Conflict(format!(
                "task \"{}\" is {}; only an assigned task that has not started can be handed to a device",
                task.title, task.status
            )));
        }
        let assignee = task.assignee.ok_or_else(|| {
            CoreError::Invalid(format!("task \"{}\" has no assignee", task.title))
        })?;
        if self
            .runs
            .list_for_task(task_id)
            .await?
            .iter()
            .any(|r| !r.status.is_terminal())
        {
            return Err(CoreError::Conflict(format!(
                "task \"{}\" has unfinished work on this computer",
                task.title
            )));
        }
        let record = self
            .hub
            .device(device)
            .await?
            .ok_or_else(|| CoreError::not_found("paired device", device))?;
        if record.status != PeerStatus::Active {
            return Err(CoreError::PermissionDenied(format!(
                "paired device \"{}\" has been revoked",
                record.name
            )));
        }
        if !record.grants.run_tasks {
            return Err(CoreError::PermissionDenied(format!(
                "paired device \"{}\" is not allowed to run tasks",
                record.name
            )));
        }
        if !self.hub.is_online(device) {
            return Err(CoreError::Conflict(format!(
                "paired device \"{}\" is not connected",
                record.name
            )));
        }
        let profile = self
            .directory
            .profile(assignee)
            .await?
            .ok_or_else(|| CoreError::not_found("employee", assignee))?;
        let payload = RemoteTaskPayload {
            kind: REMOTE_TASK_KIND.into(),
            title: task.title.clone(),
            description: task.description.clone(),
            acceptance_criteria: task.spec.acceptance_criteria.clone(),
            task_kind: task.spec.kind.clone(),
            employee: RemoteEmployee {
                name: profile.name,
                title: profile.title,
                instructions: profile.instructions,
            },
        };
        let bridge_task_id = TaskId::new();
        self.hub
            .submit_task(TaskSpec {
                task_id: bridge_task_id,
                payload: serde_json::to_value(&payload).map_err(internal)?,
                requirements: Default::default(),
                policy: DisconnectPolicy::Reassign {
                    grace: self.cfg.grace,
                },
                lease_ttl: self.cfg.lease_ttl,
                // This module chooses the device; an unfinished lease brings the task home.
                auto_assign: false,
            })
            .await?;
        let now = Utc::now();
        let inserted = sqlx::query(
            "INSERT INTO bridge_offloads (bridge_task_id, task_id, device_id, device_name, state, created_at)
             VALUES (?, ?, ?, ?, 'running', ?)",
        )
        .bind(bridge_task_id.to_string())
        .bind(task_id.to_string())
        .bind(device.to_string())
        .bind(&record.name)
        .bind(now.to_rfc3339())
        .execute(&self.pool)
        .await;
        if let Err(e) = inserted {
            self.cancel_bridge_task(bridge_task_id).await;
            return Err(match e {
                sqlx::Error::Database(d) if d.is_unique_violation() => CoreError::Conflict(
                    format!("task \"{}\" is already with a paired device", task.title),
                ),
                other => internal(other),
            });
        }
        let tasks = self.tasks_for(device);
        let moved = tasks
            .transition(
                task_id,
                Transition::to(TaskStatus::InProgress)
                    .with_reason(format!("Handed to paired device \"{}\"", record.name)),
            )
            .await;
        if let Err(e) = moved {
            let e = CoreError::from(e);
            self.claim(bridge_task_id, OffloadState::Recalled, &e.to_string())
                .await?;
            self.cancel_bridge_task(bridge_task_id).await;
            return Err(e);
        }
        if let Err(e) = self.hub.assign_task(bridge_task_id, device).await {
            let offload = self.offload_by_bridge(bridge_task_id).await?;
            if let Some(offload) = offload {
                self.settle_returned(&offload, &format!("it could not be offered: {e}"))
                    .await?;
            }
            return Err(e.into());
        }
        self.offload_by_bridge(bridge_task_id)
            .await?
            .ok_or_else(|| CoreError::Internal("hand-over record vanished".into()))
    }

    /// Take a task back from the device that has it: the device is told to
    /// stop (its result, should it still come, is rejected) and the task is
    /// assigned again. `None` when no device has it.
    pub async fn recall(&self, task_id: TaskId) -> CoreResult<Option<Offload>> {
        let Some(offload) = self.running_for_task(task_id).await? else {
            return Ok(None);
        };
        if !self
            .claim(
                offload.bridge_task_id,
                OffloadState::Recalled,
                "taken back by the owner",
            )
            .await?
        {
            return Ok(None);
        }
        self.cancel_bridge_task(offload.bridge_task_id).await;
        self.return_task(
            &offload,
            &format!("Taken back from paired device \"{}\"", offload.device_name),
        )
        .await?;
        self.offload_by_bridge(offload.bridge_task_id).await
    }

    /// Every hand-over of a task, oldest first.
    pub async fn offloads(&self, task_id: TaskId) -> CoreResult<Vec<Offload>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {OFFLOAD_COLS} FROM bridge_offloads WHERE task_id = ? ORDER BY created_at, rowid"
        )))
        .bind(task_id.to_string())
        .fetch_all(&self.pool)
        .await
        .map_err(internal)?;
        rows.iter().map(offload_from_row).collect()
    }

    /// Tasks currently with a device.
    pub async fn running(&self) -> CoreResult<Vec<Offload>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {OFFLOAD_COLS} FROM bridge_offloads WHERE state = 'running' ORDER BY created_at, rowid"
        )))
        .fetch_all(&self.pool)
        .await
        .map_err(internal)?;
        rows.iter().map(offload_from_row).collect()
    }

    async fn running_for_task(&self, task_id: TaskId) -> CoreResult<Option<Offload>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {OFFLOAD_COLS} FROM bridge_offloads WHERE task_id = ? AND state = 'running'"
        )))
        .bind(task_id.to_string())
        .fetch_optional(&self.pool)
        .await
        .map_err(internal)?;
        row.as_ref().map(offload_from_row).transpose()
    }

    async fn offload_by_bridge(&self, bridge_task_id: TaskId) -> CoreResult<Option<Offload>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {OFFLOAD_COLS} FROM bridge_offloads WHERE bridge_task_id = ?"
        )))
        .bind(bridge_task_id.to_string())
        .fetch_optional(&self.pool)
        .await
        .map_err(internal)?;
        row.as_ref().map(offload_from_row).transpose()
    }

    /// Move a running hand-over to its final state. False if something else
    /// settled it first: every outcome is applied at most once.
    async fn claim(
        &self,
        bridge_task_id: TaskId,
        state: OffloadState,
        detail: &str,
    ) -> CoreResult<bool> {
        let r = sqlx::query(
            "UPDATE bridge_offloads SET state = ?, detail = ?, settled_at = ?
             WHERE bridge_task_id = ? AND state = 'running'",
        )
        .bind(state.as_str())
        .bind(clean(detail, 1000))
        .bind(Utc::now().to_rfc3339())
        .bind(bridge_task_id.to_string())
        .execute(&self.pool)
        .await
        .map_err(internal)?;
        Ok(r.rows_affected() > 0)
    }

    /// Close the Bridge task if it is still open (best effort).
    async fn cancel_bridge_task(&self, bridge_task_id: TaskId) {
        match self.hub.cancel_task(bridge_task_id).await {
            Ok(()) | Err(BridgeError::Conflict(_) | BridgeError::NotFound { .. }) => {}
            Err(e) => {
                tracing::warn!(task = %bridge_task_id, error = %e, "could not close a bridge task")
            }
        }
    }

    /// The task is assigned again, if it is still where the hand-over left it.
    async fn return_task(&self, offload: &Offload, reason: &str) -> CoreResult<()> {
        let task = self.tasks.get_task(offload.task_id).await?;
        if task.status != TaskStatus::InProgress {
            return Ok(());
        }
        self.tasks_for(offload.device_id)
            .transition(
                offload.task_id,
                Transition::to(TaskStatus::Assigned).with_reason(clean(reason, 1000)),
            )
            .await?;
        Ok(())
    }

    async fn settle_returned(&self, offload: &Offload, why: &str) -> CoreResult<()> {
        if !self
            .claim(offload.bridge_task_id, OffloadState::Returned, why)
            .await?
        {
            return Ok(());
        }
        self.cancel_bridge_task(offload.bridge_task_id).await;
        self.return_task(
            offload,
            &format!(
                "Returned from paired device \"{}\": {why}",
                offload.device_name
            ),
        )
        .await
    }

    async fn settle_outcome(&self, offload: &Offload, outcome: &TaskOutcome) -> CoreResult<()> {
        let name = &offload.device_name;
        let error = outcome
            .error
            .as_deref()
            .map(|e| clean(e, 1000))
            .unwrap_or_default();
        let (state, detail) = match outcome.status {
            TaskOutcomeStatus::Completed => (
                OffloadState::Reviewing,
                "finished; awaiting review".to_string(),
            ),
            TaskOutcomeStatus::Failed => (OffloadState::Failed, format!("failed: {error}")),
            TaskOutcomeStatus::Canceled => {
                let why = if error.is_empty() {
                    "the device stopped the work".to_string()
                } else {
                    error.clone()
                };
                return self.settle_returned(offload, &why).await;
            }
        };
        if !self.claim(offload.bridge_task_id, state, &detail).await? {
            return Ok(());
        }
        let task = self.tasks.get_task(offload.task_id).await?;
        if task.status != TaskStatus::InProgress {
            // The owner moved the task meanwhile; the device's word does not override that.
            tracing::info!(task = %offload.task_id, status = %task.status, "a paired device's result arrived for a task that changed meanwhile; not applied");
            return Ok(());
        }
        let tasks = self.tasks_for(offload.device_id);
        match outcome.status {
            TaskOutcomeStatus::Completed => {
                let summary = outcome
                    .payload
                    .get("summary")
                    .and_then(Value::as_str)
                    .map(|s| clean(s, self.cfg.max_result_chars))
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| "(the device reported no result text)".into());
                let result = TaskResult {
                    summary,
                    ..task.result.clone().unwrap_or_default()
                };
                tasks.record_result(offload.task_id, result).await?;
                // Never completed here: the device's report is not verification.
                tasks
                    .transition(
                        offload.task_id,
                        Transition::to(TaskStatus::Reviewing).with_reason(format!(
                            "Done on paired device \"{name}\"; awaiting review. The result has not been verified."
                        )),
                    )
                    .await?;
            }
            TaskOutcomeStatus::Failed => {
                let message = if error.is_empty() {
                    format!("The work failed on paired device \"{name}\"")
                } else {
                    format!("The work failed on paired device \"{name}\": {error}")
                };
                tasks
                    .fail(
                        offload.task_id,
                        FailureInfo {
                            category: FailureCategory::Unknown,
                            message,
                        },
                    )
                    .await?;
            }
            TaskOutcomeStatus::Canceled => {}
        }
        Ok(())
    }

    /// Why a lease ended without a result, in words.
    async fn end_reason(&self, bridge_task_id: TaskId, state: LeaseState) -> String {
        let reason = self
            .hub
            .leases_for_task(bridge_task_id)
            .await
            .ok()
            .and_then(|l| l.into_iter().last())
            .and_then(|l| l.end_reason)
            .unwrap_or_default();
        let what = match state {
            LeaseState::Expired => "it stopped answering (disconnected or too slow)",
            LeaseState::Declined => "it declined the task",
            LeaseState::Released => "it gave the task back",
            _ => "the lease was taken back",
        };
        if reason.is_empty() {
            what.to_string()
        } else {
            format!("{what} ({})", clean(&reason, 300))
        }
    }

    /// Apply one hub event. Idempotent.
    pub async fn handle(&self, event: &HubEvent) -> CoreResult<()> {
        match event {
            HubEvent::TaskFinished { task, outcome, .. } => {
                if let Some(offload) = self.offload_by_bridge(*task).await?
                    && offload.state == OffloadState::Running
                {
                    self.settle_outcome(&offload, outcome).await?;
                }
            }
            HubEvent::LeaseEnded { task, state, .. } => {
                if let Some(offload) = self.offload_by_bridge(*task).await?
                    && offload.state == OffloadState::Running
                    && self
                        .hub
                        .task(*task)
                        .await?
                        .is_some_and(|t| t.state == BridgeTaskState::Pending)
                {
                    let why = self.end_reason(*task, *state).await;
                    self.settle_returned(&offload, &why).await?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Bring every running hand-over in line with the Bridge's state (after
    /// a restart, or when events were missed). Returns how many were settled.
    pub async fn reconcile(&self) -> CoreResult<usize> {
        let mut settled = 0;
        for offload in self.running().await? {
            let Some(task) = self.hub.task(offload.bridge_task_id).await? else {
                self.settle_returned(&offload, "the Bridge no longer knows the task")
                    .await?;
                settled += 1;
                continue;
            };
            match task.state {
                BridgeTaskState::Leased => continue,
                BridgeTaskState::Completed | BridgeTaskState::Failed => {
                    let outcome = task
                        .outcome
                        .unwrap_or_else(|| TaskOutcome::failed("the device's result was lost"));
                    self.settle_outcome(&offload, &outcome).await?;
                }
                BridgeTaskState::Pending => {
                    let state = self
                        .hub
                        .leases_for_task(offload.bridge_task_id)
                        .await?
                        .last()
                        .map_or(LeaseState::Expired, |l| l.state);
                    let why = self.end_reason(offload.bridge_task_id, state).await;
                    self.settle_returned(&offload, &why).await?;
                }
                BridgeTaskState::Cancelled => {
                    self.settle_returned(&offload, "the Bridge task was cancelled")
                        .await?;
                }
            }
            settled += 1;
        }
        Ok(settled)
    }

    /// Reconcile, then apply hub events as they come; reconcile again if
    /// events were missed. Runs until the hub is dropped.
    pub fn spawn(self) -> tokio::task::JoinHandle<()> {
        let mut events = self.hub.subscribe();
        tokio::spawn(async move {
            if let Err(e) = self.reconcile().await {
                tracing::error!(error = %e, "could not reconcile tasks handed to paired devices");
            }
            loop {
                match events.recv().await {
                    Ok(event) => {
                        if let Err(e) = self.handle(&event).await {
                            tracing::error!(error = %e, "could not settle a task from a paired device");
                        }
                    }
                    Err(RecvError::Lagged(missed)) => {
                        tracing::warn!(missed, "missed bridge events; reconciling");
                        if let Err(e) = self.reconcile().await {
                            tracing::error!(error = %e, "could not reconcile tasks handed to paired devices");
                        }
                    }
                    Err(RecvError::Closed) => break,
                }
            }
        })
    }
}

// ---------------------------------------------------------------------------
// Device side
// ---------------------------------------------------------------------------

/// The employee id under which a device records the runs it does for a
/// peer. It names no employee of the device's own organisation.
pub const REMOTE_WORK_EMPLOYEE: EmployeeId =
    EmployeeId(Uuid::from_u128(0x6161_692d_6272_8964_8765_2d77_6f72_6b00));

type Cancels = Arc<Mutex<HashMap<RunId, aai_bridge::app::CancelSignal>>>;

/// The device's Bridge `TaskExecutor`: tasks from the paired hub become
/// tool-less agent runs on this device's own models. See the module
/// documentation.
#[derive(Clone)]
pub struct RemoteTaskExecutor {
    engine: Engine,
    models: Arc<dyn ModelClient>,
    emergency_stop: Arc<AtomicBool>,
    cancels: Cancels,
}

impl RemoteTaskExecutor {
    /// `models` are this device's own (normally its [`crate::RoutedModels`]);
    /// `emergency_stop` is this device's own emergency-stop flag.
    pub fn new(
        db: &aai_storage::Db,
        bus: EventBus,
        models: Arc<dyn ModelClient>,
        emergency_stop: Arc<AtomicBool>,
    ) -> Self {
        let cancels: Cancels = Arc::default();
        let control = {
            let cancels = cancels.clone();
            let stop = emergency_stop.clone();
            move |run: &Run| {
                if stop.load(Ordering::SeqCst) {
                    return Some("the emergency stop is engaged on this device".to_string());
                }
                let cancelled = cancels
                    .lock()
                    .ok()
                    .and_then(|c| c.get(&run.id).map(|s| s.is_cancelled()))
                    .unwrap_or(false);
                cancelled.then(|| "the hub took the task back".to_string())
            }
        };
        let engine = Engine::new(
            db,
            bus,
            models.clone(),
            // No tools: a peer's task can use this device's models and nothing else.
            Arc::new(NoTools),
            Arc::new(control),
            EngineConfig::default(),
        );
        Self {
            engine,
            models,
            emergency_stop,
            cancels,
        }
    }

    fn needs(payload: &RemoteTaskPayload) -> ModelNeeds {
        ModelNeeds {
            tools: false,
            vision: false,
            task_kind: payload.task_kind.clone(),
            policy: Value::Null,
        }
    }

    fn parse(payload: &Value) -> Result<RemoteTaskPayload, String> {
        let parsed: RemoteTaskPayload = serde_json::from_value(payload.clone())
            .map_err(|e| format!("not an AmericanAI task: {e}"))?;
        if parsed.kind != REMOTE_TASK_KIND {
            return Err(format!("unsupported task kind {:?}", parsed.kind));
        }
        Ok(parsed)
    }

    fn register(&self, run: RunId, signal: aai_bridge::app::CancelSignal) {
        if let Ok(mut c) = self.cancels.lock() {
            c.insert(run, signal);
        }
    }

    fn unregister(&self, run: RunId) {
        if let Ok(mut c) = self.cancels.lock() {
            c.remove(&run);
        }
    }

    /// Leave a run that was abandoned mid-step as paused, not "working".
    async fn mark_stopped(&self, run: RunId, reason: &str) {
        let store = self.engine.store();
        match store.get(run).await {
            Ok(mut r) if !r.status.is_terminal() => {
                r.status = AgentStatus::Paused;
                r.state.status_reason = Some(reason.to_string());
                if let Err(e) = store.save(&mut r).await {
                    tracing::warn!(%run, error = %e, "could not record a stopped remote run");
                }
            }
            Ok(_) => {}
            Err(e) => tracing::warn!(%run, error = %e, "could not read a stopped remote run"),
        }
    }
}

fn canceled_because(reason: impl Into<String>) -> TaskOutcome {
    TaskOutcome {
        error: Some(reason.into()),
        ..TaskOutcome::canceled()
    }
}

#[async_trait]
impl TaskExecutor for RemoteTaskExecutor {
    async fn can_accept(&self, offer: &LeaseOffer) -> Result<(), String> {
        let payload = Self::parse(&offer.payload)?;
        if self.emergency_stop.load(Ordering::SeqCst) {
            return Err("the emergency stop is engaged on this device".into());
        }
        self.models
            .select(&Self::needs(&payload), 0, &[])
            .await
            .map(|_| ())
            .map_err(|f| format!("no model on this device can do this task: {}", f.message))
    }

    async fn execute(&self, task: LeasedTask, ctx: TaskContext) -> TaskOutcome {
        let payload = match Self::parse(&task.payload) {
            Ok(p) => p,
            Err(e) => return TaskOutcome::failed(e),
        };
        if self.emergency_stop.load(Ordering::SeqCst) {
            return canceled_because("the emergency stop is engaged on this device");
        }
        let run = match self
            .engine
            .start(StartRun {
                employee_id: REMOTE_WORK_EMPLOYEE,
                company_id: None,
                task_id: None,
                objective: payload.objective(),
                identity: AgentIdentity {
                    name: payload.employee.name.clone(),
                    title: payload.employee.title.clone(),
                    instructions: payload.employee.instructions.clone(),
                },
                needs: Self::needs(&payload),
            })
            .await
        {
            Ok(run) => run,
            Err(e) => return canceled_because(format!("the device could not start the work: {e}")),
        };
        self.register(run.id, ctx.cancel_signal());
        ctx.status("WORKING").await;
        let mut cancel = ctx.cancel_signal();
        let ran = tokio::select! {
            ran = self.engine.run(run.id) => Some(ran),
            _ = cancel.cancelled() => None,
        };
        self.unregister(run.id);
        let report = match ran {
            None => {
                self.mark_stopped(run.id, "the hub took the task back")
                    .await;
                return TaskOutcome::canceled();
            }
            Some(Err(e)) => return canceled_because(format!("the device's run failed: {e}")),
            Some(Ok(report)) => report,
        };
        let run = report.run;
        let reason = run.state.status_reason.clone().unwrap_or_default();
        match run.status {
            AgentStatus::Completed => TaskOutcome::completed(json!({
                "summary": run.state.result.clone().unwrap_or_default(),
                "model": run.state.current_model.as_ref().map(|m| m.model_id.clone()),
                "steps": run.state.steps,
                "input_tokens": run.state.input_tokens,
                "output_tokens": run.state.output_tokens,
            })),
            AgentStatus::Failed => TaskOutcome::failed(if reason.is_empty() {
                "the run failed".to_string()
            } else {
                reason
            }),
            AgentStatus::WaitingForResources => {
                canceled_because(format!("no model on the device is available now: {reason}"))
            }
            _ if ctx.is_cancelled() => TaskOutcome::canceled(),
            _ => canceled_because(if reason.is_empty() {
                format!("the device's run stopped ({:?})", run.status)
            } else {
                reason
            }),
        }
    }
}
