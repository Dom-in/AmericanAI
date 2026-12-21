//! The owner's side: offloading, recalling and listing tasks given to devices.

use super::{
    OFFLOAD_COLS, Offload, OffloadState, REMOTE_TASK_KIND, RemoteEmployee, RemoteTaskPayload,
    RemoteWork, RemoteWorkConfig, clean, internal, offload_from_row,
};
use crate::dispatch::EmployeeDirectory;
use aai_bridge::BridgeError;
use aai_bridge::hub::BridgeHub;
use aai_bridge::lease::{DisconnectPolicy, TaskSpec};
use aai_bridge::peers::PeerStatus;
use aai_core::id::{DeviceId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_runtime::RunStore;
use aai_tasks::{Actor, Origin, TaskService, TaskStatus, Transition};
use chrono::Utc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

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
            moving: Default::default(),
            cfg: RemoteWorkConfig::default(),
        }
    }

    pub fn with_config(mut self, cfg: RemoteWorkConfig) -> Self {
        self.cfg = cfg;
        self
    }

    /// Task changes made here read "the system, for paired device X".
    pub(super) fn tasks_for(&self, device: DeviceId) -> TaskService {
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
                // The other computer works by its own rules; ours stay here.
                instructions: String::new(),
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
        let _moving = self.moving.lock().await;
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
                self.bring_back(&offload, &format!("it could not be offered: {e}"))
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
        let _moving = self.moving.lock().await;
        let reason = format!("Taken back from paired device \"{}\"", offload.device_name);
        let (state, detail) = (OffloadState::Recalled, "taken back by the owner");
        if !self.close(&offload, state, detail, &reason).await? {
            return Ok(None);
        }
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

    pub(super) async fn offload_by_bridge(
        &self,
        bridge_task_id: TaskId,
    ) -> CoreResult<Option<Offload>> {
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
    pub(super) async fn claim(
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

    /// Whether the task is still where the hand-over left it: the owner did
    /// not move it, and nobody here took it up after an earlier attempt to
    /// close the hand-over was cut short.
    pub(super) async fn is_still_away(&self, offload: &Offload) -> CoreResult<bool> {
        let task = self.tasks.get_task(offload.task_id).await?;
        let runs = self.runs.list_for_task(offload.task_id).await?;
        Ok(task.status == TaskStatus::InProgress && runs.iter().all(|r| r.status.is_terminal()))
    }

    /// Whether nothing settled this hand-over yet.
    pub(super) async fn is_open(&self, offload: &Offload) -> CoreResult<bool> {
        let now = self.offload_by_bridge(offload.bridge_task_id).await?;
        Ok(now.is_some_and(|o| o.state == OffloadState::Running))
    }

    /// The task is assigned again, if it is still where the hand-over left it.
    async fn return_task(&self, offload: &Offload, reason: &str) -> CoreResult<()> {
        if !self.is_still_away(offload).await? {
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

    /// End a hand-over without a result: stop the device, bring the task
    /// home, then close the record. False if something settled it first. The
    /// caller holds `moving`.
    async fn close(
        &self,
        offload: &Offload,
        state: OffloadState,
        detail: &str,
        reason: &str,
    ) -> CoreResult<bool> {
        if !self.is_open(offload).await? {
            return Ok(false);
        }
        self.cancel_bridge_task(offload.bridge_task_id).await;
        let moved = self.return_task(offload, reason).await;
        // Also when the task could not move: the device has it no longer.
        let closed = self.claim(offload.bridge_task_id, state, detail).await?;
        moved?;
        Ok(closed)
    }

    /// [`Self::settle_returned`] for a caller that holds `moving`.
    pub(super) async fn bring_back(&self, offload: &Offload, why: &str) -> CoreResult<()> {
        let reason = format!(
            "Returned from paired device \"{}\": {why}",
            offload.device_name
        );
        self.close(offload, OffloadState::Returned, why, &reason)
            .await?;
        Ok(())
    }

    pub(super) async fn settle_returned(&self, offload: &Offload, why: &str) -> CoreResult<()> {
        let _moving = self.moving.lock().await;
        self.bring_back(offload, why).await
    }
}
