//! Task and project lifecycle states and their transition tables.
//!
//! The tables here are the single source of truth for which status changes
//! are structurally possible. Business gates (dependencies, evidence,
//! subtasks) are layered on top by the service.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// Lifecycle state of a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    /// Captured but not yet triaged.
    Backlog,
    /// Scoped and scheduled, waiting for its turn or its dependencies.
    Planned,
    /// All dependencies complete and nobody owns it yet: the scheduler's pool.
    Ready,
    /// Owned by an employee, work not yet started.
    Assigned,
    InProgress,
    /// Paused on something outside the dependency graph (input, approval, time).
    Waiting,
    /// Cannot proceed: a dependency failed or was cancelled, or a manual block.
    Blocked,
    Reviewing,
    Testing,
    /// Terminal. Only reachable with passing evidence for every acceptance criterion.
    Completed,
    /// The attempt failed. Not terminal: it can be retried back to `Ready`.
    Failed,
    /// Terminal.
    Cancelled,
    /// Held by a human or manager decision. Unlike `Waiting`, a pause is never
    /// lifted automatically (the readiness engine does not touch it), the task
    /// remembers the status it was paused from ([`crate::model::PauseInfo`])
    /// and the only ways out are an explicit resume back to that status or
    /// cancellation. Declared last so the order of the older statuses is stable.
    Paused,
}

use TaskStatus::*;

impl TaskStatus {
    /// Every status, in lifecycle order.
    pub const ALL: [TaskStatus; 13] = [
        Backlog, Planned, Ready, Assigned, InProgress, Waiting, Blocked, Reviewing, Testing,
        Completed, Failed, Cancelled, Paused,
    ];

    /// The statuses this one may move to. Exhaustive: anything not listed is rejected.
    pub fn allowed_next(self) -> &'static [TaskStatus] {
        match self {
            Backlog => &[Planned, Ready, Waiting, Blocked, Cancelled, Paused],
            Planned => &[Backlog, Ready, Waiting, Blocked, Cancelled, Paused],
            Ready => &[
                Backlog, Planned, Assigned, InProgress, Waiting, Blocked, Cancelled, Paused,
            ],
            Assigned => &[
                Ready, InProgress, Waiting, Blocked, Failed, Cancelled, Paused,
            ],
            InProgress => &[
                Ready, Assigned, Waiting, Blocked, Reviewing, Testing, Completed, Failed,
                Cancelled, Paused,
            ],
            Waiting => &[
                Backlog, Planned, Ready, Assigned, InProgress, Blocked, Failed, Cancelled, Paused,
            ],
            Blocked => &[
                Backlog, Planned, Ready, Assigned, InProgress, Waiting, Failed, Cancelled, Paused,
            ],
            Reviewing => &[
                InProgress, Testing, Completed, Waiting, Blocked, Failed, Cancelled, Paused,
            ],
            Testing => &[
                InProgress, Reviewing, Completed, Waiting, Blocked, Failed, Cancelled, Paused,
            ],
            Completed => &[],
            // A failed task is not in motion, so there is nothing to pause.
            Failed => &[Ready, Cancelled],
            Cancelled => &[],
            // Structurally a pause can return to any status it could have been
            // entered from; the service only ever restores the remembered one.
            Paused => &[
                Backlog, Planned, Ready, Assigned, InProgress, Waiting, Blocked, Reviewing,
                Testing, Cancelled,
            ],
        }
    }

    pub fn can_transition_to(self, to: TaskStatus) -> bool {
        self.allowed_next().contains(&to)
    }

    /// Completed and Cancelled can never change again.
    pub fn is_terminal(self) -> bool {
        matches!(self, Completed | Cancelled)
    }

    /// Work has not started: the readiness engine may move these around.
    pub fn is_pre_work(self) -> bool {
        matches!(self, Backlog | Planned | Ready | Waiting | Blocked)
    }

    /// Occupies its assignee's capacity.
    pub fn is_active(self) -> bool {
        matches!(self, Assigned | InProgress | Reviewing | Testing)
    }

    /// Somebody is actually working on it: the statuses whose time counts as
    /// time spent, and whose interruption needs the worker's run paused first.
    /// `Assigned` is owned but not started, so it is active without being work.
    pub fn is_work(self) -> bool {
        matches!(self, InProgress | Reviewing | Testing)
    }

    /// On a human/manager hold ([`TaskStatus::Paused`]).
    pub fn is_held(self) -> bool {
        matches!(self, Paused)
    }

    /// Whether a pause can be placed on a task in this status.
    pub fn can_pause(self) -> bool {
        self.can_transition_to(Paused)
    }

    /// A dependency in this state can never satisfy its dependents without intervention.
    pub fn is_broken(self) -> bool {
        matches!(self, Failed | Cancelled)
    }

    /// Statuses that require all dependencies to be Completed.
    pub fn requires_complete_dependencies(self) -> bool {
        matches!(self, Ready | Assigned | InProgress)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Backlog => "backlog",
            Planned => "planned",
            Ready => "ready",
            Assigned => "assigned",
            InProgress => "in_progress",
            Waiting => "waiting",
            Blocked => "blocked",
            Reviewing => "reviewing",
            Testing => "testing",
            Completed => "completed",
            Failed => "failed",
            Cancelled => "cancelled",
            Paused => "paused",
        }
    }
}

impl fmt::Display for TaskStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for TaskStatus {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        TaskStatus::ALL
            .into_iter()
            .find(|v| v.as_str() == s)
            .ok_or_else(|| format!("unknown task status {s:?}"))
    }
}

/// Lifecycle state of a project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectStatus {
    /// Being scoped. Its tasks are not handed to the scheduler yet.
    Planning,
    Active,
    Paused,
    Completed,
    /// Terminal.
    Cancelled,
}

impl ProjectStatus {
    pub const ALL: [ProjectStatus; 5] = [
        ProjectStatus::Planning,
        ProjectStatus::Active,
        ProjectStatus::Paused,
        ProjectStatus::Completed,
        ProjectStatus::Cancelled,
    ];

    pub fn allowed_next(self) -> &'static [ProjectStatus] {
        use ProjectStatus as P;
        match self {
            P::Planning => &[P::Active, P::Paused, P::Cancelled],
            P::Active => &[P::Planning, P::Paused, P::Completed, P::Cancelled],
            P::Paused => &[P::Planning, P::Active, P::Cancelled],
            // A completed project can be reopened when new work appears.
            P::Completed => &[P::Active],
            P::Cancelled => &[],
        }
    }

    pub fn can_transition_to(self, to: ProjectStatus) -> bool {
        self.allowed_next().contains(&to)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            ProjectStatus::Planning => "planning",
            ProjectStatus::Active => "active",
            ProjectStatus::Paused => "paused",
            ProjectStatus::Completed => "completed",
            ProjectStatus::Cancelled => "cancelled",
        }
    }
}

impl fmt::Display for ProjectStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ProjectStatus {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        ProjectStatus::ALL
            .into_iter()
            .find(|v| v.as_str() == s)
            .ok_or_else(|| format!("unknown project status {s:?}"))
    }
}

/// Task urgency. Ordered: `Low < Normal < High < Critical`.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    Low,
    #[default]
    Normal,
    High,
    Critical,
}

impl Priority {
    pub const ALL: [Priority; 4] = [
        Priority::Low,
        Priority::Normal,
        Priority::High,
        Priority::Critical,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Priority::Low => "low",
            Priority::Normal => "normal",
            Priority::High => "high",
            Priority::Critical => "critical",
        }
    }
}

impl fmt::Display for Priority {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Priority {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Priority::ALL
            .into_iter()
            .find(|v| v.as_str() == s)
            .ok_or_else(|| format!("unknown priority {s:?}"))
    }
}

#[cfg(test)]
mod tests;
