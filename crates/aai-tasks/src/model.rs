//! Domain types: projects, tasks, their specifications and results.

use crate::actor::Actor;
use crate::ids::{CustomStatusId, MilestoneId};
use crate::status::{Priority, ProjectStatus, TaskStatus};
use aai_core::id::{CompanyId, DepartmentId, EmployeeId, ProjectId, TaskId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

mod work;

pub use work::*;

/// A body of work with stated objectives, made of tasks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub id: ProjectId,
    pub company: CompanyId,
    pub name: String,
    pub description: String,
    pub objectives: Vec<String>,
    pub status: ProjectStatus,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// The unit of work.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Task {
    pub id: TaskId,
    pub company: CompanyId,
    pub project: Option<ProjectId>,
    /// Parent task when this is a subtask. Fixed at creation.
    pub parent: Option<TaskId>,
    pub department: Option<DepartmentId>,
    pub assignee: Option<EmployeeId>,
    pub title: String,
    pub description: String,
    pub priority: Priority,
    pub status: TaskStatus,
    /// Why the task is in its current status, when that needs explaining
    /// (blocked by a failed dependency, waiting on input, cancelled with its parent).
    pub status_reason: Option<StatusReason>,
    pub spec: TaskSpec,
    pub result: Option<TaskResult>,
    pub deadline: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub completed_at: Option<DateTime<Utc>>,
    /// The roadmap milestone this task counts towards.
    #[serde(default)]
    pub milestone: Option<MilestoneId>,
    /// What kind of work this is. `Other` until somebody says.
    #[serde(default)]
    pub category: TaskCategory,
    /// Sub-status of work in progress ("researching", "developing" or a
    /// user-defined label). Presentation only: it never changes a rule. Only
    /// an InProgress task has one; it is cleared when the task leaves InProgress.
    #[serde(default)]
    pub phase: Option<String>,
    /// The company-defined board column the task sits in. Its `maps_to`
    /// always equals `status`; cleared whenever the status changes.
    #[serde(default)]
    pub custom_status: Option<CustomStatusId>,
    /// The manager accountable for the task (not necessarily the one doing it).
    #[serde(default)]
    pub responsible_manager: Option<EmployeeId>,
    /// What the worker last *said* about its progress. Self-reported and
    /// labelled as such; measured progress is [`crate::progress::task_progress`].
    #[serde(default)]
    pub progress_note: Option<ProgressNote>,
    /// When the task first entered a work status (InProgress, Reviewing or
    /// Testing). `None` if work never started, or started before time tracking existed.
    #[serde(default)]
    pub started_at: Option<DateTime<Utc>>,
    /// When the task entered its current status. `None` only for tasks that
    /// have not changed status since before time tracking existed.
    #[serde(default)]
    pub status_changed_at: Option<DateTime<Utc>>,
    /// Time spent in work statuses over all *closed* intervals, in
    /// microseconds. Use [`Task::actual_seconds`] to include the open one.
    #[serde(default)]
    pub active_micros: i64,
    /// Position in the company's manual ordering (lower comes first). Any
    /// board column or list is this order filtered. Set by `reorder`.
    #[serde(default)]
    pub rank: i64,
    /// Present exactly while the task is `Paused`: what to return to.
    #[serde(default)]
    pub pause: Option<PauseInfo>,
}

impl Task {
    /// Past its deadline and not finished or cancelled.
    pub fn is_overdue(&self, now: DateTime<Utc>) -> bool {
        !self.status.is_terminal() && self.deadline.is_some_and(|d| d < now)
    }

    /// Seconds actually spent in work statuses (InProgress, Reviewing,
    /// Testing) up to `now`: the closed intervals plus the one still open if
    /// the task is being worked on. Measured from recorded status changes,
    /// never estimated; time before tracking existed is not included.
    pub fn actual_seconds(&self, now: DateTime<Utc>) -> f64 {
        let open = match self.status_changed_at {
            Some(since) if self.status.is_work() => {
                (now - since).num_microseconds().unwrap_or(0).max(0)
            }
            _ => 0,
        };
        (self.active_micros.saturating_add(open)) as f64 / 1_000_000.0
    }

    /// The status the task effectively has for rules about started work: a
    /// paused task counts as what it was paused from.
    pub fn effective_status(&self) -> TaskStatus {
        match (&self.pause, self.status) {
            (Some(p), TaskStatus::Paused) => p.from,
            _ => self.status,
        }
    }
}

/// What kind of work a task is. Used for filtering and reporting.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum TaskCategory {
    Feature,
    Bug,
    Improvement,
    Research,
    TechDebt,
    Infrastructure,
    Documentation,
    Testing,
    Release,
    /// Articles, posts, product texts, translations.
    Writing,
    /// Logos, pictures, layouts.
    Design,
    /// Answers to customers, e-mail, messages.
    Communication,
    /// Reports and numbers.
    Analysis,
    #[default]
    Other,
}

impl TaskCategory {
    pub const ALL: [TaskCategory; 14] = [
        TaskCategory::Feature,
        TaskCategory::Bug,
        TaskCategory::Improvement,
        TaskCategory::Research,
        TaskCategory::TechDebt,
        TaskCategory::Infrastructure,
        TaskCategory::Documentation,
        TaskCategory::Testing,
        TaskCategory::Release,
        TaskCategory::Writing,
        TaskCategory::Design,
        TaskCategory::Communication,
        TaskCategory::Analysis,
        TaskCategory::Other,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            TaskCategory::Feature => "feature",
            TaskCategory::Bug => "bug",
            TaskCategory::Improvement => "improvement",
            TaskCategory::Research => "research",
            TaskCategory::TechDebt => "tech_debt",
            TaskCategory::Infrastructure => "infrastructure",
            TaskCategory::Documentation => "documentation",
            TaskCategory::Testing => "testing",
            TaskCategory::Release => "release",
            TaskCategory::Writing => "writing",
            TaskCategory::Design => "design",
            TaskCategory::Communication => "communication",
            TaskCategory::Analysis => "analysis",
            TaskCategory::Other => "other",
        }
    }
}

impl fmt::Display for TaskCategory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for TaskCategory {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        TaskCategory::ALL
            .into_iter()
            .find(|v| v.as_str() == s)
            .ok_or_else(|| format!("unknown task category {s:?}"))
    }
}

/// What a pause covers. A pause is placed and lifted per scope.
///
/// JSON form: `{"kind":"project","id":"<uuid>"}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum PauseScope {
    /// One task and its open subtasks.
    Task(TaskId),
    Project(ProjectId),
    Department(DepartmentId),
    Company(CompanyId),
}

impl PauseScope {
    /// Whether lifting a pause of scope `self` also lifts a hold that was
    /// placed with scope `placed`: the same scope, or a broader one. A single
    /// task can always be resumed; a company-wide resume lifts only
    /// company-wide holds, so narrower holds placed for their own reasons survive.
    pub fn lifts(self, placed: PauseScope) -> bool {
        match (self, placed) {
            (PauseScope::Task(_), _) => true,
            (a, b) if a == b => true,
            (PauseScope::Project(_) | PauseScope::Department(_), PauseScope::Company(_)) => true,
            _ => false,
        }
    }
}

impl fmt::Display for PauseScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PauseScope::Task(id) => write!(f, "task {id}"),
            PauseScope::Project(id) => write!(f, "project {id}"),
            PauseScope::Department(id) => write!(f, "department {id}"),
            PauseScope::Company(id) => write!(f, "company {id}"),
        }
    }
}

/// The memory of a paused task: where it was, who held it and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PauseInfo {
    /// The status to return to on resume.
    pub from: TaskStatus,
    /// The reason the task carried before the pause (restored with the status,
    /// so a manual wait stays a manual wait).
    #[serde(default)]
    pub from_reason: Option<StatusReason>,
    /// The phase and custom column the task had, restored on resume when they still apply.
    #[serde(default)]
    pub from_phase: Option<String>,
    #[serde(default)]
    pub from_custom_status: Option<CustomStatusId>,
    /// The scope the pause was placed with.
    pub scope: PauseScope,
    pub by: Actor,
    #[serde(default)]
    pub reason: Option<String>,
    pub at: DateTime<Utc>,
}

/// A worker's own statement about how far along it is. Stored verbatim and
/// never used for any computed number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgressNote {
    pub text: String,
    pub by: Actor,
    pub at: DateTime<Utc>,
    /// Always true: marks the note as a claim, not a measurement.
    pub self_reported: bool,
}

/// Who or what put a task into its current status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasonSource {
    /// A caller supplied the reason. Manual holds are never lifted automatically.
    Manual,
    /// Derived from the dependency graph; re-evaluated whenever dependencies change.
    Dependency,
    /// Inherited from the parent task (e.g. cancelled together with it).
    Parent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusReason {
    pub source: ReasonSource,
    pub message: String,
}

impl StatusReason {
    pub fn manual(message: impl Into<String>) -> Self {
        Self {
            source: ReasonSource::Manual,
            message: message.into(),
        }
    }

    pub fn dependency(message: impl Into<String>) -> Self {
        Self {
            source: ReasonSource::Dependency,
            message: message.into(),
        }
    }

    pub fn parent(message: impl Into<String>) -> Self {
        Self {
            source: ReasonSource::Parent,
            message: message.into(),
        }
    }
}

/// Compact view of a task for lists of related work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskSummary {
    pub id: TaskId,
    pub title: String,
    pub status: TaskStatus,
    pub priority: Priority,
    pub assignee: Option<EmployeeId>,
}

impl From<&Task> for TaskSummary {
    fn from(t: &Task) -> Self {
        Self {
            id: t.id,
            title: t.title.clone(),
            status: t.status,
            priority: t.priority,
            assignee: t.assignee,
        }
    }
}

#[cfg(test)]
mod tests;
