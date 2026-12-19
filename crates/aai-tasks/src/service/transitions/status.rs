//! Writing a status change and re-evaluating the tasks it affects.

use super::*;

impl TaskService {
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
    pub(super) async fn reevaluate_dependents(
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
    pub(super) async fn cancel_subtasks(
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
