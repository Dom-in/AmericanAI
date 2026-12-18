//! Updating tasks and recording their results.

use super::*;

impl TaskService {
    /// Edit descriptive fields of a task. Finished and cancelled tasks are
    /// frozen: changing their criteria afterwards would falsify what was
    /// verified. Only their filing (milestone, category, responsible manager)
    /// can still be changed, since that alters nothing about the work itself.
    ///
    /// An employee may only edit a task assigned to them or that they manage;
    /// only the owner or the system may change who the responsible manager
    /// is (it decides who reviews), and the assignee may not change the
    /// spec (it holds the acceptance criteria their work is checked against).
    pub async fn update_task(&self, id: TaskId, patch: TaskPatch) -> Result<Task, TaskError> {
        let _guard = self.lock().await;
        let mut task = self.require_task(id).await?;
        match self.contributor(&task, "edit")? {
            Contributor::Authority => {}
            Contributor::Reviewer(e) | Contributor::Worker(e)
                if patch
                    .responsible_manager
                    .is_some_and(|m| m != task.responsible_manager) =>
            {
                return Err(TaskError::NotAuthorised(format!(
                    "employee {e} may not change who manages task \"{}\": that is for the owner",
                    task.title
                )));
            }
            Contributor::Worker(e) if patch.spec.as_ref().is_some_and(|s| *s != task.spec) => {
                return Err(TaskError::NotAuthorised(format!(
                    "employee {e} works on task \"{}\" and may not change its spec or acceptance criteria",
                    task.title
                )));
            }
            Contributor::Reviewer(_) | Contributor::Worker(_) => {}
        }
        let edits_content = patch.title.is_some()
            || patch.description.is_some()
            || patch.priority.is_some()
            || patch.spec.is_some()
            || patch.deadline.is_some()
            || patch.department.is_some();
        if task.status.is_terminal() && edits_content {
            return Err(TaskError::Conflict(format!(
                "task \"{}\" is {} and can no longer be edited",
                task.title, task.status
            )));
        }
        let mut changed = Vec::new();
        if let Some(title) = patch.title {
            task.title = required_text("task title", &title)?;
            changed.push("title");
        }
        if let Some(description) = patch.description {
            task.description = description.trim().to_string();
            changed.push("description");
        }
        if let Some(priority) = patch.priority {
            task.priority = priority;
            changed.push("priority");
        }
        if let Some(spec) = patch.spec {
            validate_spec(&spec)?;
            if let Some(result) = &task.result {
                validate_result(&spec, result).map_err(|e| {
                    TaskError::invalid(format!(
                        "the new spec does not fit the evidence already recorded: {e}"
                    ))
                })?;
            }
            task.spec = spec;
            changed.push("spec");
        }
        if let Some(deadline) = patch.deadline {
            task.deadline = deadline.map(|d| d.trunc_subsecs(6));
            changed.push("deadline");
        }
        if let Some(department) = patch.department {
            if let Some(d) = department {
                self.check_department(d, task.company).await?;
            }
            task.department = department;
            changed.push("department");
        }
        let mut milestones_to_sync = Vec::new();
        if let Some(milestone) = patch.milestone
            && milestone != task.milestone
        {
            if let Some(m) = milestone {
                self.check_milestone_fits(m, task.company, task.project)
                    .await?;
            }
            milestones_to_sync.extend(task.milestone);
            milestones_to_sync.extend(milestone);
            task.milestone = milestone;
            changed.push("milestone");
        }
        if let Some(category) = patch.category
            && category != task.category
        {
            task.category = category;
            changed.push("category");
        }
        if let Some(manager) = patch.responsible_manager
            && manager != task.responsible_manager
        {
            if let Some(m) = manager {
                self.check_employee(m, task.company).await?;
            }
            task.responsible_manager = manager;
            changed.push("responsible_manager");
        }
        if changed.is_empty() {
            return Ok(task);
        }
        task.updated_at = self.now();
        self.save_task(&task).await?;
        self.publish(
            EventKind::TaskUpdated,
            format!("Updated task \"{}\" ({})", task.title, changed.join(", ")),
            with(
                task_payload(&task),
                json!({"change": "task_updated", "fields": changed}),
            ),
        );
        for m in milestones_to_sync {
            self.sync_milestone(m).await?;
        }
        Ok(task)
    }

    /// Record a task's result (summary, deliverables, evidence) without
    /// changing its status, e.g. while it is being reviewed or tested.
    ///
    /// The result is *merged* into the stored one (see
    /// [`super::results::merge_result`]): evidence already recorded is never
    /// dropped, and only the owner, the system or the task's responsible
    /// manager (when not also its assignee) may add evidence. An employee may
    /// only record results on tasks assigned to them or that they manage;
    /// anything else is `NotAuthorised`.
    pub async fn record_result(&self, id: TaskId, result: TaskResult) -> Result<Task, TaskError> {
        let _guard = self.lock().await;
        let mut task = self.require_task(id).await?;
        let who = self.contributor(&task, "record a result on")?;
        if task.status.is_terminal() {
            return Err(TaskError::Conflict(format!(
                "task \"{}\" is {} and its result can no longer be changed",
                task.title, task.status
            )));
        }
        let before = task.result.as_ref().map_or(0, |r| r.evidence.len());
        let result = merge_result(task.result.as_ref(), result, who)?;
        validate_result(&task.spec, &result)?;
        let evidence = result.evidence.len();
        let evidence_added = evidence.saturating_sub(before);
        task.result = Some(result);
        task.updated_at = self.now();
        self.save_task(&task).await?;
        self.publish(
            EventKind::TaskUpdated,
            format!(
                "Recorded result for task \"{}\" ({evidence} piece(s) of evidence)",
                task.title
            ),
            with(
                task_payload(&task),
                json!({"change": "task_result_recorded", "evidence_count": evidence,
                       "evidence_added": evidence_added}),
            ),
        );
        Ok(task)
    }
}
