use super::results::{Contributor, merge_result};
use super::transitions::dependency_views;
use super::{TaskService, required_text};
use crate::actor::Actor;
use crate::board::{ColumnKey, column_of};
use crate::error::TaskError;
use crate::graph::DependencyGraph;
use crate::history::NewHistoryEntry;
use crate::ids::MilestoneId;
use crate::links::{DependencyOverride, TaskLink};
use crate::model::{Task, TaskCategory, TaskResult, TaskSpec, TaskSummary};
use crate::progress::{TaskProgress, compute_task_progress};
use crate::readiness;
use crate::repo::{RANK_STEP, TaskCursor, TaskFilter};
use crate::status::{Priority, ProjectStatus, TaskStatus};
use crate::verification::{self, UnverifiedCriterion};
use aai_core::EventKind;
use aai_core::id::{CompanyId, DepartmentId, EmployeeId, ProjectId, TaskId};
use chrono::{DateTime, SubsecRound, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{HashMap, HashSet};

/// Input for [`TaskService::create_task`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewTask {
    pub company: CompanyId,
    /// Inherited from the parent when omitted on a subtask.
    #[serde(default)]
    pub project: Option<ProjectId>,
    #[serde(default)]
    pub parent: Option<TaskId>,
    #[serde(default)]
    pub department: Option<DepartmentId>,
    #[serde(default)]
    pub assignee: Option<EmployeeId>,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub priority: Priority,
    /// Initial status: `Backlog` (default), `Planned` or `Ready`. The
    /// dependency rule may override it (e.g. Ready with unfinished dependencies becomes Planned).
    #[serde(default)]
    pub status: Option<TaskStatus>,
    #[serde(default)]
    pub spec: TaskSpec,
    #[serde(default)]
    pub deadline: Option<DateTime<Utc>>,
    /// Tasks that must be Completed before this one can start.
    #[serde(default)]
    pub dependencies: Vec<TaskId>,
    /// The roadmap milestone the task counts towards.
    #[serde(default)]
    pub milestone: Option<MilestoneId>,
    #[serde(default)]
    pub category: TaskCategory,
    /// The manager accountable for the task.
    #[serde(default)]
    pub responsible_manager: Option<EmployeeId>,
}

impl NewTask {
    pub fn new(company: CompanyId, title: impl Into<String>) -> Self {
        Self {
            company,
            project: None,
            parent: None,
            department: None,
            assignee: None,
            title: title.into(),
            description: String::new(),
            priority: Priority::default(),
            status: None,
            spec: TaskSpec::default(),
            deadline: None,
            dependencies: Vec::new(),
            milestone: None,
            category: TaskCategory::default(),
            responsible_manager: None,
        }
    }
}

/// Fields to change on a task; `None` leaves a field untouched. For the
/// clearable fields, `Some(None)` clears and `Some(Some(x))` sets.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskPatch {
    pub title: Option<String>,
    pub description: Option<String>,
    pub priority: Option<Priority>,
    pub spec: Option<TaskSpec>,
    pub deadline: Option<Option<DateTime<Utc>>>,
    pub department: Option<Option<DepartmentId>>,
    /// Attach to (or detach from) a milestone. Attaching open work to a
    /// milestone that was already reached re-opens it.
    pub milestone: Option<Option<MilestoneId>>,
    pub category: Option<TaskCategory>,
    pub responsible_manager: Option<Option<EmployeeId>>,
}

/// A task with its immediate neighbourhood in the graph.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskDetail {
    pub task: Task,
    /// What this task depends on.
    pub dependencies: Vec<TaskSummary>,
    /// What depends on this task.
    pub dependents: Vec<TaskSummary>,
    pub subtasks: Vec<TaskSummary>,
    /// Direct dependencies that still gate this task: not Completed and not overridden.
    pub blocking: Vec<TaskId>,
    /// Acceptance criteria still lacking passing evidence.
    pub unverified_criteria: Vec<UnverifiedCriterion>,
    /// Whether the current result is fully backed by passing evidence.
    pub verified: bool,
    /// Authorised decisions to start despite an incomplete dependency.
    pub dependency_overrides: Vec<DependencyOverride>,
    /// Related files, commits, pull requests, URLs and runs.
    pub links: Vec<TaskLink>,
    /// Measured progress (never the worker's own estimate).
    pub progress: TaskProgress,
    /// The board column the task is shown in.
    pub column: ColumnKey,
    /// Seconds actually spent in work statuses so far.
    pub actual_seconds: f64,
}

/// A task and, recursively, its subtasks (oldest first).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskNode {
    pub task: Task,
    pub children: Vec<TaskNode>,
}

impl TaskNode {
    /// Number of tasks in this subtree, including the root.
    pub fn size(&self) -> usize {
        1 + self.children.iter().map(TaskNode::size).sum::<usize>()
    }
}

/// Reject specs that would corrupt progress maths or evidence checks.
fn validate_spec(spec: &TaskSpec) -> Result<(), TaskError> {
    for (name, value) in [
        ("estimated_effort", spec.estimated_effort),
        ("budget_usd", spec.budget_usd),
    ] {
        if let Some(v) = value
            && (!v.is_finite() || v < 0.0)
        {
            return Err(TaskError::invalid(format!(
                "{name} must be a finite, non-negative number (got {v})"
            )));
        }
    }
    if let Some(i) = spec
        .acceptance_criteria
        .iter()
        .position(|c| c.trim().is_empty())
    {
        return Err(TaskError::invalid(format!(
            "acceptance criterion #{i} is empty"
        )));
    }
    Ok(())
}

pub(crate) fn validate_result(spec: &TaskSpec, result: &TaskResult) -> Result<(), TaskError> {
    let errors = verification::result_shape_errors(spec, result);
    if errors.is_empty() {
        Ok(())
    } else {
        Err(TaskError::invalid(errors.join("; ")))
    }
}

pub(crate) fn task_payload(task: &Task) -> serde_json::Value {
    json!({
        "task_id": task.id,
        "company_id": task.company,
        "project_id": task.project,
        "parent_id": task.parent,
        "assignee_id": task.assignee,
        "status": task.status,
    })
}

pub(crate) fn with(mut payload: serde_json::Value, extra: serde_json::Value) -> serde_json::Value {
    if let (Some(base), serde_json::Value::Object(extra)) = (payload.as_object_mut(), extra) {
        base.extend(extra);
    }
    payload
}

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
            category: new.category,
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
        let previous = t.assignee.replace(employee);
        t.updated_at = self.now();
        self.save_task(&t).await?;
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

    pub async fn get_task(&self, id: TaskId) -> Result<Task, TaskError> {
        self.require_task(id).await
    }

    /// Tasks matching the filter, oldest first. See `list_tasks_sorted` for
    /// other orders and `search_tasks` for ranked full-text search.
    pub async fn list_tasks(&self, filter: &TaskFilter) -> Result<Vec<Task>, TaskError> {
        Ok(self.tasks().list_at(filter, self.now()).await?)
    }

    /// One page of [`TaskService::list_tasks`]: at most `limit` tasks
    /// (clamped to 1..=1000) after `after`, oldest first. Pass
    /// [`TaskCursor::after`] of the last task returned to get the next page;
    /// a page shorter than `limit` is the last one.
    pub async fn list_tasks_page(
        &self,
        filter: &TaskFilter,
        after: Option<TaskCursor>,
        limit: u32,
    ) -> Result<Vec<Task>, TaskError> {
        Ok(self
            .tasks()
            .list_page_at(filter, self.now(), after.as_ref(), limit)
            .await?)
    }

    /// A task with its dependencies, dependents, subtasks and verification state.
    pub async fn task_detail(&self, id: TaskId) -> Result<TaskDetail, TaskError> {
        let task = self.require_task(id).await?;
        let dependencies = self
            .load_tasks(self.deps().dependencies_of(id).await?)
            .await?;
        let dependents = self
            .load_tasks(self.deps().dependents_of(id).await?)
            .await?;
        let subtasks = self
            .tasks()
            .list(&TaskFilter::default().with_parent(id))
            .await?;
        let dependency_overrides = self.links().overrides_of(id).await?;
        let overridden: HashSet<TaskId> =
            dependency_overrides.iter().map(|o| o.depends_on).collect();
        Ok(TaskDetail {
            links: self.links().links_of(id).await?,
            progress: self.task_progress(id).await?,
            column: column_of(&task),
            actual_seconds: task.actual_seconds(self.now()),
            dependency_overrides,
            blocking: dependencies
                .iter()
                .filter(|d| d.status != TaskStatus::Completed && !overridden.contains(&d.id))
                .map(|d| d.id)
                .collect(),
            unverified_criteria: verification::unverified_criteria(
                &task.spec,
                task.result.as_ref(),
            ),
            verified: verification::is_verified(&task.spec, task.result.as_ref()),
            dependencies: dependencies.iter().map(TaskSummary::from).collect(),
            dependents: dependents.iter().map(TaskSummary::from).collect(),
            subtasks: subtasks.iter().map(TaskSummary::from).collect(),
            task,
        })
    }

    /// The task and all its descendants as a tree.
    pub async fn subtask_tree(&self, root: TaskId) -> Result<TaskNode, TaskError> {
        let root = self.require_task(root).await?;
        let all = self.tasks().descendants(root.id, root.company).await?;
        let mut children: HashMap<TaskId, Vec<Task>> = HashMap::new();
        for t in all {
            if let Some(p) = t.parent {
                children.entry(p).or_default().push(t);
            }
        }
        Ok(build_tree(root, &mut children))
    }

    /// The company's dependency graph, for analysis (critical path, blockers, ordering).
    pub async fn dependency_graph(&self, company: CompanyId) -> Result<DependencyGraph, TaskError> {
        self.snapshot(company).await?.graph()
    }

    /// Measured progress of one task: see [`compute_task_progress`] for the rule.
    pub async fn task_progress(&self, id: TaskId) -> Result<TaskProgress, TaskError> {
        let task = self.require_task(id).await?;
        // Progress only looks down the tree, so only the descendants are read.
        let all = self.tasks().descendants(task.id, task.company).await?;
        let mut children: HashMap<TaskId, Vec<&Task>> = HashMap::new();
        for t in &all {
            if let Some(p) = t.parent {
                children.entry(p).or_default().push(t);
            }
        }
        Ok(compute_task_progress(&task, &children))
    }

    /// Direct dependencies of a task that still gate it: not Completed and
    /// not covered by an authorised override.
    pub(crate) async fn incomplete_dependencies(
        &self,
        task: TaskId,
    ) -> Result<Vec<TaskId>, TaskError> {
        let deps = self
            .load_tasks(self.deps().dependencies_of(task).await?)
            .await?;
        let overridden = self.overridden_dependencies(task).await?;
        Ok(deps
            .iter()
            .filter(|d| d.status != TaskStatus::Completed && !overridden.contains(&d.id))
            .map(|d| d.id)
            .collect())
    }

    /// The dependencies of `task` whose gate has been lifted by an override.
    pub(crate) async fn overridden_dependencies(
        &self,
        task: TaskId,
    ) -> Result<HashSet<TaskId>, TaskError> {
        Ok(self
            .links()
            .overrides_of(task)
            .await?
            .into_iter()
            .map(|o| o.depends_on)
            .collect())
    }

    pub(crate) async fn load_tasks(&self, ids: Vec<TaskId>) -> Result<Vec<Task>, TaskError> {
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            out.push(self.require_task(id).await?);
        }
        Ok(out)
    }

    /// Ids of the task's ancestors (parent, grandparent, ...), nearest first.
    async fn ancestors_of(&self, task: &Task) -> Result<Vec<TaskId>, TaskError> {
        let mut out = Vec::new();
        let mut cursor = task.parent;
        while let Some(id) = cursor {
            out.push(id);
            cursor = self.require_task(id).await?.parent;
        }
        Ok(out)
    }

    pub(crate) async fn check_employee(
        &self,
        employee: EmployeeId,
        company: CompanyId,
    ) -> Result<(), TaskError> {
        match self.refs().employee_company(employee).await? {
            None => Err(TaskError::not_found("employee", employee)),
            Some(c) if c != company => Err(TaskError::CrossCompany(format!(
                "employee {employee} belongs to another company"
            ))),
            Some(_) => Ok(()),
        }
    }

    pub(crate) async fn check_department(
        &self,
        department: DepartmentId,
        company: CompanyId,
    ) -> Result<(), TaskError> {
        match self.refs().department_company(department).await? {
            None => Err(TaskError::not_found("department", department)),
            Some(c) if c != company => Err(TaskError::CrossCompany(format!(
                "department {department} belongs to another company"
            ))),
            Some(_) => Ok(()),
        }
    }
}

fn build_tree(task: Task, children: &mut HashMap<TaskId, Vec<Task>>) -> TaskNode {
    let kids = children.remove(&task.id).unwrap_or_default();
    TaskNode {
        task,
        children: kids.into_iter().map(|k| build_tree(k, children)).collect(),
    }
}
