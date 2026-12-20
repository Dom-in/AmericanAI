//! Dependencies and assignment.

use super::*;
use crate::service::delegation::Delegation;

impl TaskService {
    /// Make `task` depend on `depends_on`.
    ///
    /// Rejected when it would create a cycle (the error carries the loop),
    /// cross companies, make a subtask depend on its own ancestor, or put an
    /// unfinished dependency under a task whose work has already started.
    /// Adding an existing dependency is a no-op. The task's status is then
    /// re-evaluated: a Ready task gaining an unfinished dependency drops back
    /// to Planned.
    pub async fn add_dependency(
        &self,
        task: TaskId,
        depends_on: TaskId,
    ) -> Result<Task, TaskError> {
        let _guard = self.lock().await;
        let t = self.require_task(task).await?;
        let d = self.require_task(depends_on).await?;
        if t.company != d.company {
            return Err(TaskError::CrossCompany(format!(
                "task \"{}\" and dependency \"{}\" belong to different companies",
                t.title, d.title
            )));
        }
        if t.status.is_terminal() {
            return Err(TaskError::Conflict(format!(
                "task \"{}\" is {}; its dependencies are frozen",
                t.title, t.status
            )));
        }
        // A paused task counts as what it was paused from: pausing started
        // work must not open a door to putting unfinished work underneath it.
        let effective = t.effective_status();
        if !effective.is_pre_work() && d.status != TaskStatus::Completed {
            return Err(TaskError::Conflict(format!(
                "task \"{}\" is already {}; it cannot gain the unfinished dependency \"{}\" ({})",
                t.title, effective, d.title, d.status
            )));
        }
        let snapshot = self.snapshot(t.company).await?;
        let by_id = snapshot.by_id();
        let mut cursor = t.parent;
        while let Some(pid) = cursor {
            if pid == depends_on {
                return Err(TaskError::invalid(format!(
                    "a subtask cannot depend on its ancestor \"{}\": the ancestor cannot complete before its subtasks",
                    d.title
                )));
            }
            cursor = by_id.get(&pid).and_then(|p| p.parent);
        }
        let mut graph = snapshot.graph()?;
        let added =
            graph
                .add_dependency(task, depends_on)
                .map_err(|e| match TaskError::from(e) {
                    // Show the loop with task titles: ids alone are unreadable.
                    TaskError::DependencyCycle { path, .. } => {
                        let rendered = path
                            .iter()
                            .map(|id| {
                                by_id
                                    .get(id)
                                    .map_or_else(|| id.to_string(), |t| format!("\"{}\"", t.title))
                            })
                            .collect::<Vec<_>>()
                            .join(" -> ");
                        TaskError::DependencyCycle { path, rendered }
                    }
                    other => other,
                })?;
        if !added {
            return Ok(t);
        }
        self.deps().add(task, depends_on).await?;
        self.publish(
            EventKind::TaskUpdated,
            format!("Task \"{}\" now depends on \"{}\"", t.title, d.title),
            with(
                task_payload(&t),
                json!({"change": "dependency_added", "depends_on_id": depends_on}),
            ),
        );
        self.reevaluate(task).await?;
        self.require_task(task).await
    }

    /// Remove a dependency and re-evaluate the task (it may become Ready).
    /// An override recorded on the edge disappears with it.
    pub async fn remove_dependency(
        &self,
        task: TaskId,
        depends_on: TaskId,
    ) -> Result<Task, TaskError> {
        let _guard = self.lock().await;
        let t = self.require_task(task).await?;
        if !self.deps().remove(task, depends_on).await? {
            return Err(TaskError::not_found(
                "dependency",
                format!("{task} -> {depends_on}"),
            ));
        }
        self.publish(
            EventKind::TaskUpdated,
            format!(
                "Task \"{}\" no longer depends on task {depends_on}",
                t.title
            ),
            with(
                task_payload(&t),
                json!({"change": "dependency_removed", "depends_on_id": depends_on}),
            ),
        );
        self.reevaluate(task).await?;
        self.require_task(task).await
    }

    /// Give a task an owner. An employee may only do this as the task's
    /// responsible manager when not also its assignee.
    ///
    /// A Ready task becomes Assigned. A task that cannot start yet keeps its
    /// status and is merely earmarked: it becomes Assigned (not Ready) once its
    /// dependencies complete. Reassigning work in flight keeps its status.
    ///
    /// Passing a task to someone other than its last assignee counts against
    /// the company's re-delegation cap ([`Self::delegation_cap`]); over the
    /// cap the task goes to the owner and this returns
    /// [`TaskError::DelegationCapped`]. The owner is never capped.
    pub async fn assign(&self, task: TaskId, employee: EmployeeId) -> Result<Task, TaskError> {
        let _guard = self.lock().await;
        let mut t = self.require_task(task).await?;
        if t.status.is_terminal() {
            return Err(TaskError::Conflict(format!(
                "task \"{}\" is {} and cannot be assigned",
                t.title, t.status
            )));
        }
        self.check_reassign(&t)?;
        if t.assignee == Some(employee) {
            return Ok(t);
        }
        self.check_employee(employee, t.company).await?;
        let record = match self.check_delegation(&t, employee).await? {
            Delegation::Allowed(record) => record,
            Delegation::Capped { redelegations, cap } => {
                return Err(self
                    .escalate_delegation(&mut t, employee, redelegations, cap)
                    .await);
            }
        };
        let previous = t.assignee.replace(employee);
        t.updated_at = self.now();
        self.save_task(&t).await?;
        self.record_delegation(task, record).await?;
        self.publish(
            EventKind::TaskAssigned,
            format!(
                "Task \"{}\" assigned to {}",
                t.title,
                self.employee_label(employee).await
            ),
            with(task_payload(&t), json!({"previous_assignee_id": previous})),
        );
        if t.status == TaskStatus::Ready {
            let blocking = self.incomplete_dependencies(task).await?;
            if blocking.is_empty() {
                self.set_status(&mut t, TaskStatus::Assigned, None, "assigned")
                    .await?;
            } else {
                // A Ready task with unfinished dependencies is stale state; correct it.
                self.reevaluate(task).await?;
                t = self.require_task(task).await?;
            }
        }
        Ok(t)
    }

    /// Remove a task's owner. Assigned or in-progress work returns to Ready
    /// for the scheduler; other statuses are kept. Same authorization as
    /// [`Self::assign`].
    pub async fn unassign(&self, task: TaskId) -> Result<Task, TaskError> {
        let _guard = self.lock().await;
        let mut t = self.require_task(task).await?;
        if t.status.is_terminal() {
            return Err(TaskError::Conflict(format!(
                "task \"{}\" is {} and cannot be unassigned",
                t.title, t.status
            )));
        }
        self.check_reassign(&t)?;
        let Some(previous) = t.assignee.take() else {
            return Ok(t);
        };
        t.updated_at = self.now();
        self.save_task(&t).await?;
        self.publish(
            EventKind::TaskAssigned,
            format!(
                "Task \"{}\" unassigned from {}",
                t.title,
                self.employee_label(previous).await
            ),
            with(task_payload(&t), json!({"previous_assignee_id": previous})),
        );
        if matches!(t.status, TaskStatus::Assigned | TaskStatus::InProgress) {
            self.set_status(&mut t, TaskStatus::Ready, None, "unassigned")
                .await?;
        }
        Ok(t)
    }
}
