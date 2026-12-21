//! Creating tasks.

use super::*;
use crate::suggest_kind;

impl TaskService {
    /// Create a task, optionally as a subtask and with dependencies.
    ///
    /// All references must exist and belong to the task's company. The initial
    /// status is then corrected by the dependency rule, so the returned task
    /// may be Ready (all dependencies already complete), Planned or Blocked
    /// rather than what was asked for.
    pub async fn create_task(&self, new: NewTask) -> Result<Task, TaskError> {
        let _guard = self.lock().await;
        let title = required_text("task title", &new.title)?;
        validate_spec(&new.spec)?;
        let requested = new.status.unwrap_or(TaskStatus::Backlog);
        if !matches!(
            requested,
            TaskStatus::Backlog | TaskStatus::Planned | TaskStatus::Ready
        ) {
            return Err(TaskError::invalid(format!(
                "a new task must start as backlog, planned or ready, not {requested}"
            )));
        }
        self.require_company(new.company).await?;
        if let Actor::Employee(e) = self.actor()
            && new.responsible_manager == Some(e)
        {
            return Err(TaskError::NotAuthorised(format!(
                "employee {e} may not name themselves responsible manager of a task they create: the manager reviews the work"
            )));
        }

        let mut project = new.project;
        let mut ancestors = Vec::new();
        if let Some(parent_id) = new.parent {
            let parent = self.require_task(parent_id).await?;
            if parent.company != new.company {
                return Err(TaskError::CrossCompany(format!(
                    "parent task {parent_id} belongs to another company"
                )));
            }
            if parent.status.is_terminal() {
                return Err(TaskError::Conflict(format!(
                    "cannot add a subtask to \"{}\": it is already {}",
                    parent.title, parent.status
                )));
            }
            match (project, parent.project) {
                (None, inherited) => project = inherited,
                (Some(p), inherited) if Some(p) != inherited => {
                    return Err(TaskError::invalid(
                        "a subtask must belong to the same project as its parent",
                    ));
                }
                _ => {}
            }
            ancestors = self.ancestors_of(&parent).await?;
            ancestors.push(parent.id);
        }
        if let Some(pid) = project {
            let p = self.require_project(pid).await?;
            if p.company != new.company {
                return Err(TaskError::CrossCompany(format!(
                    "project {pid} belongs to another company"
                )));
            }
            if matches!(
                p.status,
                ProjectStatus::Completed | ProjectStatus::Cancelled
            ) {
                return Err(TaskError::Conflict(format!(
                    "cannot add tasks to project \"{}\": it is {}",
                    p.name, p.status
                )));
            }
        }
        if let Some(d) = new.department {
            self.check_department(d, new.company).await?;
        }
        if let Some(e) = new.assignee {
            self.check_employee(e, new.company).await?;
        }
        if let Some(m) = new.responsible_manager {
            self.check_employee(m, new.company).await?;
        }
        if let Some(m) = new.milestone {
            self.check_milestone_fits(m, new.company, project).await?;
        }

        let mut dependencies = new.dependencies;
        dependencies.sort();
        dependencies.dedup();
        let mut dep_tasks = Vec::with_capacity(dependencies.len());
        for dep in &dependencies {
            let d = self.require_task(*dep).await?;
            if d.company != new.company {
                return Err(TaskError::CrossCompany(format!(
                    "dependency {dep} belongs to another company"
                )));
            }
            if ancestors.contains(dep) {
                return Err(TaskError::invalid(format!(
                    "a subtask cannot depend on its ancestor \"{}\": the ancestor cannot complete before its subtasks",
                    d.title
                )));
            }
            dep_tasks.push(d);
        }

        // A kind of its own (an answer in the chat, say) is not ours to name.
        let own_kind = (new.spec.kind.as_deref())
            .is_some_and(|k| !k.is_empty() && k.parse::<TaskCategory>().is_err());
        let category = new.category.unwrap_or_else(|| {
            (!own_kind)
                .then(|| suggest_kind(&title, None))
                .flatten()
                .map_or(TaskCategory::Other, |s| s.category)
        });

        let at = self.now();
        let rank = self
            .tasks()
            .max_rank(new.company)
            .await?
            .saturating_add(RANK_STEP);
        let mut task = Task {
            id: TaskId::new(),
            company: new.company,
            project,
            parent: new.parent,
            department: new.department,
            assignee: new.assignee,
            title,
            description: new.description.trim().to_string(),
            priority: new.priority,
            status: requested,
            status_reason: None,
            spec: new.spec,
            result: None,
            deadline: new.deadline.map(|d| d.trunc_subsecs(6)),
            created_at: at,
            updated_at: at,
            completed_at: None,
            milestone: new.milestone,
            category,
            phase: None,
            custom_status: None,
            responsible_manager: new.responsible_manager,
            progress_note: None,
            started_at: None,
            status_changed_at: Some(at),
            active_micros: 0,
            rank,
            pause: None,
        };
        let views = dependency_views(&dep_tasks, &HashSet::new());
        if let Some(adj) = readiness::evaluate(task.status, None, &views) {
            task.status = adj.to;
            task.status_reason = adj.reason;
        }
        // Ready means "startable and unowned"; an owned startable task is Assigned.
        if task.status == TaskStatus::Ready && task.assignee.is_some() {
            task.status = TaskStatus::Assigned;
        }

        let created = NewHistoryEntry {
            task: task.id,
            company: task.company,
            from: None,
            to: task.status,
            at,
            actor: self.actor(),
            reason: task.status_reason.as_ref().map(|r| r.message.clone()),
            cause: "created",
            failure_category: None,
            origin: self.origin().cloned(),
        };
        self.tasks().insert(&task, &dependencies, &created).await?;
        self.publish(
            EventKind::TaskCreated,
            format!("Created task \"{}\" ({})", task.title, task.status),
            with(
                task_payload(&task),
                json!({"dependencies": dependencies, "priority": task.priority}),
            ),
        );
        if let Some(e) = task.assignee {
            self.publish(
                EventKind::TaskAssigned,
                format!(
                    "Task \"{}\" assigned to {}",
                    task.title,
                    self.employee_label(e).await
                ),
                with(task_payload(&task), json!({"previous_assignee_id": null})),
            );
        }
        if let Some(m) = task.milestone {
            // New open work re-opens a milestone that had been reached.
            self.sync_milestone(m).await?;
        }
        Ok(task)
    }
}
