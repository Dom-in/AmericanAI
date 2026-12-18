use super::TaskService;
use super::results::merge_result;
use super::tasks::{task_payload, validate_result, with as merge};
use crate::actor::Actor;
use crate::error::TaskError;
use crate::history::NewHistoryEntry;
use crate::model::{FailureCategory, FailureInfo, PauseScope, StatusReason, Task, TaskResult};
use crate::readiness::{self, DependencyView};
use crate::repo::TaskFilter;
use crate::status::TaskStatus;
use crate::verification;
use aai_core::EventKind;
use aai_core::id::{CompanyId, TaskId};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{HashMap, HashSet};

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

/// Dependencies as the readiness rule should see them: one that has been
/// overridden counts as satisfied, whatever its real status.
pub(crate) fn dependency_views<'a>(
    deps: &'a [Task],
    overridden: &HashSet<TaskId>,
) -> Vec<DependencyView<'a>> {
    deps.iter()
        .map(|d| DependencyView {
            id: d.id,
            title: &d.title,
            status: if overridden.contains(&d.id) {
                TaskStatus::Completed
            } else {
                d.status
            },
        })
        .collect()
}

impl TaskService {
    /// Move a task to another status, enforcing every rule of the engine:
    ///
    /// * the move must be in the transition table ([`TaskStatus::allowed_next`]);
    /// * Ready/Assigned/InProgress require every dependency to be Completed
    ///   (or explicitly overridden, see `override_dependency`);
    /// * Assigned/InProgress require an assignee;
    /// * Completed requires passing evidence for every acceptance criterion,
    ///   no recorded failure or failing tests, and no open subtasks;
    /// * Failed requires a failure description (in the result or as the reason);
    /// * Paused places a hold on this one task (see `pause_tasks`); a paused
    ///   task can only be resumed (`resume_tasks`) or cancelled.
    ///
    /// Knock-on effects are applied and reported: completing promotes
    /// dependents whose dependencies are now all complete; failing or
    /// cancelling blocks direct dependents; cancelling also cancels open
    /// subtasks; retrying a failed task releases dependents it had blocked.
    ///
    /// Moving an Assigned/InProgress task to Ready releases it (clears the
    /// assignee). Any other move to Ready on an owned task lands on Assigned.
    ///
    /// Every status change, cascades included, is written to the status
    /// history together with this handle's actor.
    ///
    /// An employee may only move a task assigned to them or one they are the
    /// responsible manager of, and only in that capacity (see
    /// `results::may_change_status`); anything else is `NotAuthorised`.
    pub async fn transition(
        &self,
        id: TaskId,
        request: Transition,
    ) -> Result<TransitionOutcome, TaskError> {
        let _guard = self.lock().await;
        self.transition_locked(id, request, "transition").await
    }

    /// [`TaskService::transition`] for callers that already hold the write lock.
    pub(crate) async fn transition_locked(
        &self,
        id: TaskId,
        request: Transition,
        cause: &'static str,
    ) -> Result<TransitionOutcome, TaskError> {
        let mut task = self.require_task(id).await?;
        let from = task.status;
        let to = request.to;
        if !from.can_transition_to(to) {
            return Err(TaskError::InvalidTransition { from, to });
        }
        self.check_status_change(&task, to)?;
        let reason = request
            .reason
            .map(|r| r.trim().to_string())
            .filter(|r| !r.is_empty());
        if from == TaskStatus::Paused && to != TaskStatus::Cancelled {
            return Err(paused_error(&task));
        }
        if to == TaskStatus::Paused {
            if request.result.is_some() {
                return Err(TaskError::invalid(
                    "a pause cannot carry a result: record the result first, then pause",
                ));
            }
            self.hold(&mut task, PauseScope::Task(id), reason).await?;
            return Ok(TransitionOutcome {
                task,
                side_effects: Vec::new(),
            });
        }
        if let Some(result) = request.result {
            // The owner and the system hand in a complete result; an employee's
            // result is merged under the same rules as `record_result`, so a
            // worker cannot verify their own task by completing it.
            let result = match self.actor() {
                Actor::Employee(_) => {
                    let who = self.contributor(&task, "hand in a result for")?;
                    merge_result(task.result.as_ref(), result, who)?
                }
                Actor::Owner | Actor::System => result,
            };
            validate_result(&task.spec, &result)?;
            task.result = Some(result);
        }
        self.check_gates(&task, to, reason.is_some()).await?;

        let mut released = None;
        match to {
            TaskStatus::Failed => {
                let result = task.result.get_or_insert_with(TaskResult::default);
                if result.failure.is_none() {
                    let message = reason.clone().ok_or_else(failure_description_missing)?;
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
            .set_status(&mut task, to, reason.map(StatusReason::manual), cause)
            .await?;
        if let Some(previous) = released {
            self.publish(
                EventKind::TaskAssigned,
                format!(
                    "Task \"{}\" released by {}",
                    task.title,
                    self.employee_label(previous).await
                ),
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

    /// The business gates on moving `task` (as it would be stored) to `to`,
    /// beyond the transition table. Reads only; used both by the real
    /// transition and to validate a board move before anything is touched.
    pub(crate) async fn check_gates(
        &self,
        task: &Task,
        to: TaskStatus,
        has_reason: bool,
    ) -> Result<(), TaskError> {
        if to.requires_complete_dependencies() {
            let blocking = self.incomplete_dependencies(task.id).await?;
            if !blocking.is_empty() {
                return Err(TaskError::DependenciesIncomplete {
                    task: task.id,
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
        match to {
            TaskStatus::Completed => self.check_completion(task).await,
            TaskStatus::Failed => {
                let described = task.result.as_ref().is_some_and(|r| r.failure.is_some());
                if described || has_reason {
                    Ok(())
                } else {
                    Err(failure_description_missing())
                }
            }
            _ => Ok(()),
        }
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
    /// Paused tasks are never touched.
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
        let overridden: HashSet<(TaskId, TaskId)> = self
            .links()
            .overrides_for_company(company)
            .await?
            .into_iter()
            .map(|o| (o.task, o.depends_on))
            .collect();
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
                    status: if overridden.contains(&(task.id, d.id)) {
                        TaskStatus::Completed
                    } else {
                        d.status
                    },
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

    /// Write a status change, its history entry (in the same database
    /// transaction) and publish it. Returns `None` when the task already has
    /// the resulting status (only its reason is refreshed).
    ///
    /// This is the single place a stored task changes status (apart from the
    /// compare-and-set in `claim`), so the bookkeeping that hangs off a
    /// status lives here: time accounting, the phase and custom column that
    /// belong to the old status, the pause memory, and milestone tracking.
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
        let at = self.now();
        task.status = to;
        task.status_reason = reason;
        task.updated_at = at;
        if from == to {
            self.save_task(task).await?;
            return Ok(None);
        }
        // Time actually worked: close the interval that just ended.
        if from.is_work()
            && let Some(since) = task.status_changed_at
        {
            let spent = (at - since).num_microseconds().unwrap_or(0).max(0);
            task.active_micros = task.active_micros.saturating_add(spent);
        }
        task.status_changed_at = Some(at);
        if to.is_work() && task.started_at.is_none() {
            task.started_at = Some(at);
        }
        if to == TaskStatus::Completed {
            task.completed_at = Some(at);
        }
        if to != TaskStatus::InProgress {
            task.phase = None;
        }
        // A custom column belongs to the status it maps to.
        task.custom_status = None;
        if from == TaskStatus::Paused {
            task.pause = None;
        }
        let message = task.status_reason.as_ref().map(|r| r.message.clone());
        let entry = NewHistoryEntry {
            task: task.id,
            company: task.company,
            from: Some(from),
            to,
            at,
            actor: self.actor(),
            reason: message.clone(),
            cause,
            failure_category: (to == TaskStatus::Failed)
                .then(|| task.result.as_ref().and_then(|r| r.failure.as_ref()))
                .flatten()
                .map(|f| f.category),
            origin: self.origin().cloned(),
        };
        if !self.tasks().update_with_history(task, &entry).await? {
            return Err(TaskError::not_found("task", task.id));
        }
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
        if let Some(milestone) = task.milestone {
            self.sync_milestone(milestone).await?;
        }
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
        let overridden = self.overridden_dependencies(id).await?;
        let views = dependency_views(&deps, &overridden);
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

/// The refusal for any attempt to move a paused task other than by resuming or cancelling it.
pub(crate) fn paused_error(task: &Task) -> TaskError {
    let by = task
        .pause
        .as_ref()
        .map_or_else(String::new, |p| format!(" by {}", p.by));
    TaskError::Conflict(format!(
        "task \"{}\" is paused{by}; resume it before changing its status (it can still be cancelled)",
        task.title
    ))
}

fn failure_description_missing() -> TaskError {
    TaskError::invalid(
        "failing a task requires a failure description: pass a reason or a result with failure info",
    )
}
