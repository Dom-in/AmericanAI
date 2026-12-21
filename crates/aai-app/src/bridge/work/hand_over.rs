//! The main computer's side: giving one of its tasks to a linked computer
//! that allows it, following it, and taking it back.

use super::run::{ASKING, NEEDS_OWNER, WORKING};
use super::*;
use aai_core::id::TaskId;
use aai_security::{Action, Actor, Resource};
use aai_storage::sqlx;
use aai_tasks::TaskStatus;
use aai_workforce::{Offload, OffloadState};
use serde_json::json;

/// Where a task is that was given to a linked computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HandOverStage {
    /// Sent, nothing heard yet.
    Sent,
    /// Waits for its owner's yes, there.
    Asking,
    Working,
    /// Something in it waits for a person there.
    NeedsOwner,
    /// It came back with a result, to be checked here.
    Done,
    Failed,
    /// It came back undone.
    Returned,
    TakenBack,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HandOver {
    pub task_id: TaskId,
    pub device_id: DeviceId,
    pub device_name: String,
    pub stage: HandOverStage,
    pub detail: Option<String>,
    pub created_at: DateTime<Utc>,
}

impl AppCore {
    async fn may_hand_over(
        &self,
        actor: &Actor,
        task: TaskId,
        what: &str,
        to: Option<DeviceId>,
    ) -> CoreResult<()> {
        let company = self.tasks.get_task(task).await?.company;
        let resource = Resource::Task {
            company,
            task: Some(task),
        };
        self.security
            .require_and_record(
                actor,
                Action::TaskUpdate,
                &resource,
                json!({ "change": what, "device": to }),
            )
            .await?;
        Ok(())
    }

    /// Let a linked computer do this task. Its title, text and acceptance
    /// criteria, and the name and title of who does it here, are sent; no
    /// role instructions, no files and no accounts.
    pub async fn bridge_hand_over(
        &self,
        actor: &Actor,
        task: TaskId,
        device: DeviceId,
    ) -> CoreResult<HandOver> {
        self.not_during_stop()?;
        self.may_hand_over(actor, task, "hand_over", Some(device))
            .await?;
        if self.is_task_running(task) {
            return Err(CoreError::Conflict(
                "someone here is working on this task".into(),
            ));
        }
        let Some(engine) = self.bridge.engine_if_built() else {
            return Err(CoreError::Conflict("that computer is not connected".into()));
        };
        let offload = engine.work.offload(task, device).await?;
        self.hand_over_view(&engine, offload).await
    }

    /// Take a task back. The other computer is told to stop; a result that
    /// still comes is not used.
    pub async fn bridge_take_back(&self, actor: &Actor, task: TaskId) -> CoreResult<()> {
        self.may_hand_over(actor, task, "take_back", None).await?;
        // Also with the Bridge off: the task must not stay stuck.
        let engine = self.bridge_engine().await?;
        engine.work.recall(task).await?;
        Ok(())
    }

    /// The last time this task was given away, if it was.
    pub async fn bridge_hand_over_of(
        &self,
        actor: &Actor,
        task: TaskId,
    ) -> CoreResult<Option<HandOver>> {
        self.require_task_view(actor, task).await?;
        let Some(engine) = self.bridge.engine_if_built() else {
            return Ok(None);
        };
        match engine.work.offloads(task).await?.pop() {
            Some(o) => Ok(Some(self.hand_over_view(&engine, o).await?)),
            None => Ok(None),
        }
    }

    async fn hand_over_view(&self, engine: &Engine, o: Offload) -> CoreResult<HandOver> {
        let stage = match o.state {
            OffloadState::Running => {
                let lease = engine.hub.live_lease(o.bridge_task_id).await?;
                match lease.and_then(|l| l.status).as_deref() {
                    Some(ASKING) => HandOverStage::Asking,
                    Some(WORKING) => HandOverStage::Working,
                    Some(NEEDS_OWNER) => HandOverStage::NeedsOwner,
                    _ => HandOverStage::Sent,
                }
            }
            OffloadState::Reviewing => HandOverStage::Done,
            OffloadState::Failed => HandOverStage::Failed,
            OffloadState::Returned => HandOverStage::Returned,
            OffloadState::Recalled => HandOverStage::TakenBack,
        };
        Ok(HandOver {
            task_id: o.task_id,
            device_id: o.device_id,
            device_name: o.device_name,
            stage,
            detail: o.detail,
            created_at: o.created_at,
        })
    }

    /// Work here must not start on a task a linked computer has.
    pub(crate) async fn refuse_if_handed_over(&self, task: TaskId) -> CoreResult<()> {
        let away: Option<(String,)> = sqlx::query_as(
            "SELECT device_name FROM bridge_offloads WHERE task_id = ? AND state = 'running'",
        )
        .bind(task.to_string())
        .fetch_optional(self.db.pool())
        .await
        .map_err(|e| CoreError::Internal(format!("tasks on linked computers: {e}")))?;
        match away {
            Some((name,)) => Err(CoreError::Conflict(format!(
                "{name} is working on this task; take it back first"
            ))),
            None => Ok(()),
        }
    }

    /// Take back what the owner moved on here meanwhile (finished, paused,
    /// cancelled), so the other computer does not go on with it; everything
    /// when the Bridge is switched off (`all`). One that cannot come back is
    /// logged and does not hold up the others.
    pub(in crate::bridge) async fn take_back_left(&self, all: bool) -> CoreResult<()> {
        let Some(engine) = self.bridge.engine_if_built() else {
            return Ok(());
        };
        for o in engine.work.running().await? {
            let gone = match self.tasks.get_task(o.task_id).await {
                Ok(t) => t.status != TaskStatus::InProgress,
                Err(_) => true,
            };
            if (all || gone)
                && let Err(e) = engine.work.recall(o.task_id).await
            {
                tracing::error!(task = %o.task_id, error = %e, "a task on a linked computer could not be taken back");
            }
        }
        Ok(())
    }
}
