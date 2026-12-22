//! The owner's side: settling what comes back from devices, and the event loop.

use super::{Offload, OffloadState, RemoteWork, clean};
use aai_bridge::hub::HubEvent;
use aai_bridge::lease::{BridgeTaskState, LeaseState};
use aai_bridge::protocol::{TaskOutcome, TaskOutcomeStatus};
use aai_core::CoreResult;
use aai_core::id::TaskId;
use aai_tasks::{FailureCategory, FailureInfo, TaskResult, TaskStatus, Transition};
use serde_json::Value;
use tokio::sync::broadcast::error::RecvError;

impl RemoteWork {
    async fn settle_outcome(&self, offload: &Offload, outcome: &TaskOutcome) -> CoreResult<()> {
        let _moving = self.moving.lock().await;
        if !self.is_open(offload).await? {
            return Ok(());
        }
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
                return self.bring_back(offload, &why).await;
            }
        };
        let applied = self.apply_outcome(offload, outcome, &error).await;
        self.claim(offload.bridge_task_id, state, &detail).await?;
        applied
    }

    /// Put the device's result or failure on the task.
    async fn apply_outcome(
        &self,
        offload: &Offload,
        outcome: &TaskOutcome,
        error: &str,
    ) -> CoreResult<()> {
        let name = &offload.device_name;
        let task = self.tasks.get_task(offload.task_id).await?;
        if !self.is_still_away(offload).await? {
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
