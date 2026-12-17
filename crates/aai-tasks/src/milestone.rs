//! Milestones, development phases and the roadmap view.
//!
//! A milestone's state is never set by hand: its status, progress and whether
//! it has been reached are all derived from the tasks attached to it. The
//! functions here are pure; `TaskService` only loads their inputs.

use crate::board::{ColumnKey, column_of};
use crate::ids::MilestoneId;
use crate::model::{Task, TaskCategory};
use crate::progress::{Completion, TaskCounts, completion, count_tasks};
use crate::status::{Priority, TaskStatus};
use aai_core::id::{CompanyId, EmployeeId, ProjectId, TaskId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Where a milestone stands, derived from its tasks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MilestoneStatus {
    /// No tasks, or every task cancelled: nothing to measure.
    Empty,
    /// Has tasks, none of them started or completed.
    NotStarted,
    /// At least one task was started or completed, and work remains.
    InProgress,
    /// Every non-cancelled task is Completed.
    Reached,
}

/// The stored part of a milestone (everything except what is derived).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MilestoneRecord {
    pub id: MilestoneId,
    pub company: CompanyId,
    pub project: Option<ProjectId>,
    pub name: String,
    pub description: String,
    pub due_date: Option<DateTime<Utc>>,
    pub phase: Option<String>,
    pub order: i64,
    pub reached_at: Option<DateTime<Utc>>,
    pub first_reached_at: Option<DateTime<Utc>>,
    pub reach_count: u32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// A checkpoint on the roadmap: a named set of tasks, optionally inside a
/// project and a development phase.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Milestone {
    pub id: MilestoneId,
    pub company: CompanyId,
    /// When set, only tasks of this project may be attached.
    pub project: Option<ProjectId>,
    pub name: String,
    pub description: String,
    pub due_date: Option<DateTime<Utc>>,
    /// Free development-phase label, e.g. "Phase 3". Milestones sharing a
    /// label are grouped together on the roadmap.
    pub phase: Option<String>,
    /// Position among the company's milestones (lower first).
    pub order: i64,
    /// Derived from the milestone's tasks at the moment it was loaded.
    pub status: MilestoneStatus,
    /// When the milestone was (most recently) reached. Cleared if open work
    /// is attached afterwards, set again when that work completes.
    pub reached_at: Option<DateTime<Utc>>,
    /// The first time it was ever reached; never cleared.
    pub first_reached_at: Option<DateTime<Utc>>,
    /// How many times it has been reached (more than 1 after a re-open).
    pub reach_count: u32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Milestone {
    /// Combine the stored record with the status derived from `tasks`
    /// (the tasks attached to this milestone).
    pub fn from_record<'a>(
        record: MilestoneRecord,
        tasks: impl IntoIterator<Item = &'a Task>,
    ) -> Self {
        Self {
            id: record.id,
            company: record.company,
            project: record.project,
            name: record.name,
            description: record.description,
            due_date: record.due_date,
            phase: record.phase,
            order: record.order,
            status: milestone_status(tasks),
            reached_at: record.reached_at,
            first_reached_at: record.first_reached_at,
            reach_count: record.reach_count,
            created_at: record.created_at,
            updated_at: record.updated_at,
        }
    }

    /// Past its due date without being reached.
    pub fn is_overdue(&self, now: DateTime<Utc>) -> bool {
        self.status != MilestoneStatus::Reached && self.due_date.is_some_and(|d| d < now)
    }
}

/// The derived status of a milestone given the tasks attached to it.
pub fn milestone_status<'a>(tasks: impl IntoIterator<Item = &'a Task>) -> MilestoneStatus {
    let live: Vec<&Task> = tasks
        .into_iter()
        .filter(|t| t.status != TaskStatus::Cancelled)
        .collect();
    if live.is_empty() {
        MilestoneStatus::Empty
    } else if live.iter().all(|t| t.status == TaskStatus::Completed) {
        MilestoneStatus::Reached
    } else if live
        .iter()
        .any(|t| t.status == TaskStatus::Completed || t.status.is_work() || t.started_at.is_some())
    {
        MilestoneStatus::InProgress
    } else {
        MilestoneStatus::NotStarted
    }
}

/// A milestone with its measured progress.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MilestoneProgress {
    pub milestone: Milestone,
    pub counts: TaskCounts,
    /// `None` when there is nothing to measure (no tasks, or all cancelled):
    /// an empty milestone is neither 0% nor 100% done.
    pub completion: Option<Completion>,
    /// Past its due date and not reached.
    pub overdue: bool,
}

/// Measure one milestone from the tasks attached to it.
pub fn compute_milestone_progress(
    record: MilestoneRecord,
    tasks: &[&Task],
    now: DateTime<Utc>,
) -> MilestoneProgress {
    let milestone = Milestone::from_record(record, tasks.iter().copied());
    MilestoneProgress {
        overdue: milestone.is_overdue(now),
        counts: count_tasks(tasks.iter().copied(), now),
        completion: completion(tasks.iter().copied()),
        milestone,
    }
}

/// A task as the roadmap lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoadmapTask {
    pub id: TaskId,
    pub title: String,
    pub status: TaskStatus,
    pub priority: Priority,
    pub category: TaskCategory,
    pub assignee: Option<EmployeeId>,
    pub deadline: Option<DateTime<Utc>>,
    pub parent: Option<TaskId>,
    /// The board column the task is shown in.
    pub column: ColumnKey,
}

impl From<&Task> for RoadmapTask {
    fn from(t: &Task) -> Self {
        Self {
            id: t.id,
            title: t.title.clone(),
            status: t.status,
            priority: t.priority,
            category: t.category,
            assignee: t.assignee,
            deadline: t.deadline,
            parent: t.parent,
            column: column_of(t),
        }
    }
}

/// One milestone on the roadmap with its tasks (in manual order).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoadmapMilestone {
    pub milestone: Milestone,
    pub counts: TaskCounts,
    pub completion: Option<Completion>,
    pub overdue: bool,
    pub tasks: Vec<RoadmapTask>,
}

/// A development phase: the milestones sharing a phase label.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoadmapPhase {
    /// `None` groups the milestones that carry no phase label.
    pub phase: Option<String>,
    pub milestones: Vec<RoadmapMilestone>,
    /// Over every task of the phase's milestones.
    pub counts: TaskCounts,
    pub completion: Option<Completion>,
    pub milestones_reached: usize,
}

/// Tasks that belong to no listed milestone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoadmapUnscheduled {
    pub tasks: Vec<RoadmapTask>,
    pub counts: TaskCounts,
    pub completion: Option<Completion>,
}

/// Phases -> milestones -> tasks, with counts at every level.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Roadmap {
    pub company: CompanyId,
    /// Set when the roadmap is restricted to one project.
    pub project: Option<ProjectId>,
    /// In roadmap order: by the earliest milestone of each phase.
    pub phases: Vec<RoadmapPhase>,
    pub unscheduled: RoadmapUnscheduled,
    /// Over every task in scope, scheduled or not.
    pub counts: TaskCounts,
    pub completion: Option<Completion>,
    pub computed_at: DateTime<Utc>,
}

/// Roadmap order of milestones: `order`, then due date (undated last), then age.
fn milestone_order(a: &MilestoneRecord, b: &MilestoneRecord) -> std::cmp::Ordering {
    a.order
        .cmp(&b.order)
        .then_with(|| match (a.due_date, b.due_date) {
            (Some(x), Some(y)) => x.cmp(&y),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        })
        .then_with(|| a.created_at.cmp(&b.created_at))
        .then_with(|| a.id.cmp(&b.id))
}

/// Manual order of tasks: rank, then age.
pub(crate) fn rank_order(a: &Task, b: &Task) -> std::cmp::Ordering {
    a.rank
        .cmp(&b.rank)
        .then_with(|| a.created_at.cmp(&b.created_at))
        .then_with(|| a.id.cmp(&b.id))
}

/// Assemble the roadmap from the milestones and tasks in scope.
///
/// Milestones are sorted into roadmap order and grouped by phase label; a
/// phase appears where its first milestone falls. Tasks whose milestone is
/// not among `milestones` are listed under `unscheduled`.
pub fn build_roadmap(
    company: CompanyId,
    project: Option<ProjectId>,
    mut milestones: Vec<MilestoneRecord>,
    tasks: &[Task],
    now: DateTime<Utc>,
) -> Roadmap {
    milestones.sort_by(milestone_order);
    let mut by_milestone: HashMap<MilestoneId, Vec<&Task>> = HashMap::new();
    let mut unscheduled: Vec<&Task> = Vec::new();
    let known: std::collections::HashSet<MilestoneId> = milestones.iter().map(|m| m.id).collect();
    for t in tasks {
        match t.milestone.filter(|m| known.contains(m)) {
            Some(m) => by_milestone.entry(m).or_default().push(t),
            None => unscheduled.push(t),
        }
    }
    unscheduled.sort_by(|a, b| rank_order(a, b));

    let mut phases: Vec<(Option<String>, Vec<RoadmapMilestone>, Vec<&Task>)> = Vec::new();
    for record in milestones {
        let mut own = by_milestone.remove(&record.id).unwrap_or_default();
        own.sort_by(|a, b| rank_order(a, b));
        let phase = record.phase.clone();
        let progress = compute_milestone_progress(record, &own, now);
        let entry = RoadmapMilestone {
            milestone: progress.milestone,
            counts: progress.counts,
            completion: progress.completion,
            overdue: progress.overdue,
            tasks: own.iter().map(|t| RoadmapTask::from(*t)).collect(),
        };
        match phases.iter_mut().find(|(p, _, _)| *p == phase) {
            Some((_, list, all)) => {
                list.push(entry);
                all.extend(own);
            }
            None => phases.push((phase, vec![entry], own)),
        }
    }

    Roadmap {
        company,
        project,
        phases: phases
            .into_iter()
            .map(|(phase, milestones, all)| RoadmapPhase {
                phase,
                milestones_reached: milestones
                    .iter()
                    .filter(|m| m.milestone.status == MilestoneStatus::Reached)
                    .count(),
                counts: count_tasks(all.iter().copied(), now),
                completion: completion(all.iter().copied()),
                milestones,
            })
            .collect(),
        unscheduled: RoadmapUnscheduled {
            tasks: unscheduled.iter().map(|t| RoadmapTask::from(*t)).collect(),
            counts: count_tasks(unscheduled.iter().copied(), now),
            completion: completion(unscheduled.iter().copied()),
        },
        counts: count_tasks(tasks, now),
        completion: completion(tasks),
        computed_at: now,
    }
}
