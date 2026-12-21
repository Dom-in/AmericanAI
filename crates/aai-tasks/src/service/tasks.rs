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

mod create;
mod queries;
mod relations;
mod update;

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
    /// The kind of work. When nobody said, it is suggested from the title
    /// ([`crate::suggest_kind`]); it can be changed later.
    #[serde(default)]
    pub category: Option<TaskCategory>,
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
            category: None,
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
        // For the activity line in the owner's language (the summary is English).
        "title": task.title,
        "company_id": task.company,
        "project_id": task.project,
        "parent_id": task.parent,
        "assignee_id": task.assignee,
        "status": task.status,
        "task_kind": task.spec.kind,
    })
}

pub(crate) fn with(mut payload: serde_json::Value, extra: serde_json::Value) -> serde_json::Value {
    if let (Some(base), serde_json::Value::Object(extra)) = (payload.as_object_mut(), extra) {
        base.extend(extra);
    }
    payload
}
