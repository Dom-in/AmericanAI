use super::tasks::{task_payload, validate_result, with as merge};
use super::{TaskService, now};
use crate::error::TaskError;
use crate::model::{FailureCategory, FailureInfo, StatusReason, Task, TaskResult};
use crate::readiness::{self, DependencyView};
use crate::repo::TaskFilter;
use crate::status::TaskStatus;
use crate::verification;
use aai_core::EventKind;
use aai_core::id::{CompanyId, TaskId};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;

/// A requested status change.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Transition {
    pub to: TaskStatus,
    /// Why. Recorded on the task; for Waiting/Blocked it marks a manual hold
    /// that the engine will not lift on its own. For Failed it becomes the
    /// failure message when the result carries no `FailureInfo`.
    #[serde(default)]
    pub reason: Option<String>,
    /// Replaces the task's stored result as part of the transition. This is
    /// how evidence is supplied when completing a task.
    #[serde(default)]
    pub result: Option<TaskResult>,
}

impl Transition {
    pub fn to(to: TaskStatus) -> Self {
        Self {
            to,
            reason: None,
            result: None,
        }
    }

    pub fn with_reason(mut self, reason: impl Into<String>) -> Self {
        self.reason = Some(reason.into());
        self
    }

    pub fn with_result(mut self, result: TaskResult) -> Self {
        self.result = Some(result);
        self
    }
}

/// One status change that actually happened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusChange {
    pub task: TaskId,
    pub from: TaskStatus,
    pub to: TaskStatus,
    pub reason: Option<String>,
}

/// The result of a transition: the task itself plus everything it set in motion.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TransitionOutcome {
    pub task: Task,
    /// Changes to *other* tasks: dependents promoted to Ready or marked
    /// Blocked, subtasks cancelled with their parent.
    pub side_effects: Vec<StatusChange>,
}

impl TransitionOutcome {
    /// Ids of other tasks that ended up in the given status because of this transition.
    pub fn affected(&self, status: TaskStatus) -> Vec<TaskId> {
        self.side_effects
            .iter()
            .filter(|c| c.to == status)
            .map(|c| c.task)
            .collect()
    }
}

impl TaskService {
    /// Move a task to another status, enforcing every rule of the engine:
    ///
    /// * the move must be in the transition table ([`TaskStatus::allowed_next`]);
    /// * Ready/Assigned/InProgress require every dependency to be Completed;
    /// * Assigned/InProgress require an assignee;
    /// * Completed requires passing evidence for every acceptance criterion,
    ///   no recorded failure or failing tests, and no open subtasks;
    /// * Failed requires a failure description (in the result or as the reason).
    ///
    /// Knock-on effects are applied and reported: completing promotes
    /// dependents whose dependencies are now all complete; failing or
    /// cancelling blocks direct dependents; cancelling also cancels open
    /// subtasks; retrying a failed task releases dependents it had blocked.
    ///
    /// Moving an Assigned/InProgress task to Ready releases it (clears the
    /// assignee). Any other move to Ready on an owned task lands on Assigned.
    pub async fn transition(
        &self,
        id: TaskId,
        request: Transition,
    ) -> Result<TransitionOutcome, TaskError> {
        let _guard = self.lock().await;
        let mut task = self.require_task(id).await?;
        let from = task.status;
        let to = request.to;
        if !from.can_transition_to(to) {
            return Err(TaskError::InvalidTransition { from, to });
        }
        let reason = request
            .reason
            .map(|r| r.trim().to_string())
            .filter(|r| !r.is_empty());
        if let Some(result) = request.result {
            validate_result(&task.spec, &result)?;
            task.result = Some(result);
        }

        if to.requires_complete_dependencies() {
            let blocking = self.incomplete_dependencies(id).await?;
            if !blocking.is_empty() {
                return Err(TaskError::DependenciesIncomplete {
                    task: id,
                    to,
                    blocking,
                });
            }
        }
        if matches!(to, TaskStatus::Assigned | TaskStatus::InProgress) && task.assignee.is_none() {
            return Err(TaskError::invalid(format!(
                "task \"{}\" needs an assignee before it can be {to}",
                task.title
            )));
        }

        let mut released = None;
        match to {
            TaskStatus::Completed => self.check_completion(&task).await?,
            TaskStatus::Failed => {
                let result = task.result.get_or_insert_with(TaskResult::default);
                if result.failure.is_none() {
                    let message = reason.clone().ok_or_else(|| {
                        TaskError::invalid("failing a task requires a failure description: pass a reason or a result with failure info")
                    })?;
                    result.failure = Some(FailureInfo {
                        category: FailureCategory::Unknown,
                        message,
                    });
                }
            }
            TaskStatus::Ready => {
                // A retry starts clean: the old failure must not veto the next completion.
                if from == TaskStatus::Failed
                    && let Some(result) = task.result.as_mut()
                {
                    result.failure = None;
                }
                if from.is_active() {
                    released = task.assignee.take();
                }
            }
            _ => {}
        }

        let change = self
            .set_status(
                &mut task,
                to,
                reason.map(StatusReason::manual),
                "transition",
            )
            .await?;
        if let Some(previous) = released {
            self.publish(
                EventKind::TaskAssigned,
                format!("Task \"{}\" released by employee {previous}", task.title),
                merge(
                    task_payload(&task),
                    json!({"previous_assignee_id": previous}),
                ),
            );
        }
        let mut side_effects = Vec::new();
        if change.is_some() {
            if task.status == TaskStatus::Cancelled {
                self.cancel_subtasks(&task, &mut side_effects).await?;
            }
            self.reevaluate_dependents(id, &mut side_effects).await?;
        }
        Ok(TransitionOutcome { task, side_effects })
    }

    /// Complete a task with the given result. Shorthand for a `Completed` transition.
    pub async fn complete(
        &self,
        id: TaskId,
        result: TaskResult,
    ) -> Result<TransitionOutcome, TaskError> {
        self.transition(
            id,
            Transition::to(TaskStatus::Completed).with_result(result),
        )
        .await
    }

    /// Mark a task failed, recording why. Any result already stored is kept.
    pub async fn fail(
        &self,
        id: TaskId,
        failure: FailureInfo,
    ) -> Result<TransitionOutcome, TaskError> {
        let mut result = self.require_task(id).await?.result.unwrap_or_default();
        let reason = failure.message.clone();
        result.failure = Some(failure);
        self.transition(
            id,
            Transition::to(TaskStatus::Failed)
                .with_reason(reason)
                .with_result(result),
        )
        .await
    }

    /// Cancel a task (and, with it, its open subtasks).
    pub async fn cancel(
        &self,
        id: TaskId,
        reason: impl Into<String>,
    ) -> Result<TransitionOutcome, TaskError> {
        self.transition(
            id,
            Transition::to(TaskStatus::Cancelled).with_reason(reason),
        )
        .await
    }

    /// Put a failed task back in play.
    pub async fn retry(&self, id: TaskId) -> Result<TransitionOutcome, TaskError> {
        self.transition(id, Transition::to(TaskStatus::Ready)).await
    }

    /// Recompute Ready/Blocked across a company's whole graph from stored
    /// state. Idempotent; run it after a restart (a crash between a status
    /// change and its knock-on effects is healed here). Returns what changed.
    pub async fn refresh_readiness(
        &self,
        company: CompanyId,
    ) -> Result<Vec<StatusChange>, TaskError> {
        let _guard = self.lock().await;
        let snapshot = self.snapshot(company).await?;
        let by_id = snapshot.by_id();
        let mut deps_of: HashMap<TaskId, Vec<TaskId>> = HashMap::new();
        for (task, depends_on) in &snapshot.edges {
            deps_of.entry(*task).or_default().push(*depends_on);
        }
        // Adjustments only touch tasks that have not started, and the rule only
        // looks at whether dependencies are Completed/Failed/Cancelled, so one
        // pass over the original snapshot is exact regardless of order.
        let mut changes = Vec::new();
        for task in snapshot.tasks.iter().filter(|t| t.status.is_pre_work()) {
            let views: Vec<DependencyView<'_>> = deps_of
                .get(&task.id)
                .into_iter()
                .flatten()
                .filter_map(|d| by_id.get(d))
                .map(|d| DependencyView {
                    id: d.id,
                    title: &d.title,
                    status: d.status,
                })
                .collect();
            if let Some(adj) = readiness::evaluate(task.status, task.status_reason.as_ref(), &views)
            {
                let mut task = task.clone();
                if let Some(change) = self
                    .set_status(&mut task, adj.to, adj.reason, "readiness_refresh")
                    .await?
                {
                    changes.push(change);
                }
            }
        }
        Ok(changes)
    }

    /// The gate on `Completed`: proof, not assertion.
    async fn check_completion(&self, task: &Task) -> Result<(), TaskError> {
        if let Some(result) = &task.result {
            if let Some(failure) = &result.failure {
                return Err(TaskError::invalid(format!(
                    "task \"{}\" cannot be completed: its result records a failure ({})",
                    task.title, failure.message
                )));
            }
            if let Some(tests) = result.test_results.as_ref().filter(|t| t.failed > 0) {
                return Err(TaskError::invalid(format!(
                    "task \"{}\" cannot be completed: its result reports {} failing test(s)",
                    task.title, tests.failed
                )));
            }
        }
        let unverified = verification::unverified_criteria(&task.spec, task.result.as_ref());
        if !unverified.is_empty() {
            return Err(TaskError::UnverifiedCriteria {
                task: task.id,
                unverified,
            });
        }
        let open: Vec<TaskId> = self
            .tasks()
            .list(&TaskFilter::default().with_parent(task.id))
            .await?
            .iter()
            .filter(|c| !c.status.is_terminal())
            .map(|c| c.id)
            .collect();
        if !open.is_empty() {
            return Err(TaskError::OpenSubtasks {
                task: task.id,
                open,
            });
        }
        Ok(())
    }

    /// Write a status change and publish it. Returns `None` when the task
    /// already has the resulting status (only its reason is refreshed).
    ///
    /// `Ready` on an owned task resolves to `Assigned`: Ready is reserved for
    /// work the scheduler may hand out.
    pub(crate) async fn set_status(
        &self,
        task: &mut Task,
        to: TaskStatus,
        reason: Option<StatusReason>,
        cause: &'static str,
    ) -> Result<Option<StatusChange>, TaskError> {
        let to = if to == TaskStatus::Ready && task.assignee.is_some() {
            TaskStatus::Assigned
        } else {
            to
        };
        let from = task.status;
        if from == to && task.status_reason == reason {
            return Ok(None);
        }
        let at = now();
        task.status = to;
        task.status_reason = reason;
        task.updated_at = at;
        if to == TaskStatus::Completed {
            task.completed_at = Some(at);
        }
        self.save_task(task).await?;
        if from == to {
            return Ok(None);
        }
        let message = task.status_reason.as_ref().map(|r| r.message.clone());
        let summary = match &message {
            Some(m) => format!("Task \"{}\" moved from {from} to {to}: {m}", task.title),
            None => format!("Task \"{}\" moved from {from} to {to}", task.title),
        };
        self.publish(
            EventKind::TaskStatusChanged,
            summary,
            merge(
                task_payload(task),
                json!({"from": from, "to": to, "reason": message, "cause": cause}),
            ),
        );
        Ok(Some(StatusChange {
            task: task.id,
            from,
            to,
            reason: message,
        }))
    }

    /// Apply the readiness rule to one task.
    pub(crate) async fn reevaluate(&self, id: TaskId) -> Result<Option<StatusChange>, TaskError> {
        let mut task = self.require_task(id).await?;
        if !task.status.is_pre_work() {
            return Ok(None);
        }
        let deps = self
            .load_tasks(self.deps().dependencies_of(id).await?)
            .await?;
        let views: Vec<DependencyView<'_>> = deps
            .iter()
            .map(|d| DependencyView {
                id: d.id,
                title: &d.title,
                status: d.status,
            })
            .collect();
        match readiness::evaluate(task.status, task.status_reason.as_ref(), &views) {
            Some(adj) => {
                self.set_status(&mut task, adj.to, adj.reason, "dependency_change")
                    .await
            }
            None => Ok(None),
        }
    }

    /// Apply the readiness rule to everything that directly depends on `id`.
    async fn reevaluate_dependents(
        &self,
        id: TaskId,
        out: &mut Vec<StatusChange>,
    ) -> Result<(), TaskError> {
        for dependent in self.deps().dependents_of(id).await? {
            if let Some(change) = self.reevaluate(dependent).await? {
                out.push(change);
            }
        }
        Ok(())
    }

    /// Cancel every open descendant of a cancelled task, then let the tasks
    /// that depended on them know.
    async fn cancel_subtasks(
        &self,
        parent: &Task,
        out: &mut Vec<StatusChange>,
    ) -> Result<(), TaskError> {
        let mut cancelled = Vec::new();
        let mut queue = vec![(parent.id, parent.title.clone())];
        while let Some((pid, title)) = queue.pop() {
            for mut child in self
                .tasks()
                .list(&TaskFilter::default().with_parent(pid))
                .await?
            {
                queue.push((child.id, child.title.clone()));
                if child.status.is_terminal() {
                    continue;
                }
                let reason = StatusReason::parent(format!("parent task \"{title}\" was cancelled"));
                if let Some(change) = self
                    .set_status(
                        &mut child,
                        TaskStatus::Cancelled,
                        Some(reason),
                        "parent_cancelled",
                    )
                    .await?
                {
                    cancelled.push(child.id);
                    out.push(change);
                }
            }
        }
        for id in cancelled {
            self.reevaluate_dependents(id, out).await?;
        }
        Ok(())
    }
}
