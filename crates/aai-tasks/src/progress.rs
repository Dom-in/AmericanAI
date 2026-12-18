//! Progress reporting, computed only from task state and evidence.
//!
//! Nothing here can be set by a caller: every number is derived from stored
//! tasks at the moment of the call. The computations are pure functions (the
//! clock is a parameter); the `TaskService` methods at the bottom only load data.

use crate::error::TaskError;
use crate::graph::DependencyGraph;
use crate::model::{ProgressNote, Task};
use crate::service::TaskService;
use crate::status::{Priority, ProjectStatus, TaskStatus};
use crate::verification;
use aai_core::id::{CompanyId, EmployeeId, ProjectId, TaskId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

mod risks;
mod task;

pub use risks::*;
pub use task::*;

/// What `percent_complete` was measured in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgressBasis {
    /// Weighted by `TaskSpec::estimated_effort`; every counted task had an estimate.
    Effort,
    /// Plain task count, because at least one counted task had no estimate.
    TaskCount,
}

/// Counts shared by project and company reports.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TaskCounts {
    pub total: usize,
    /// Every status is present, zero included.
    pub by_status: BTreeMap<TaskStatus, usize>,
    pub completed: usize,
    /// Neither Completed nor Cancelled (Failed tasks are remaining work).
    pub remaining: usize,
    pub failed: usize,
    pub blocked: usize,
    pub cancelled: usize,
    /// Assigned, InProgress, Reviewing or Testing.
    pub in_flight: usize,
    /// Not finished and past the deadline.
    pub overdue: usize,
    /// Completed with passing evidence for everything claimed.
    pub verified_completions: usize,
    /// Completed without evidence (only possible for tasks with no acceptance criteria).
    pub unverified_completions: usize,
    /// On a human/manager hold. Counted as remaining work, not as in flight.
    #[serde(default)]
    pub paused: usize,
}

/// Completion ratio and how it was measured.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Completion {
    /// 0.0 ..= 100.0
    pub percent: f64,
    pub basis: ProgressBasis,
    /// Completed amount, in effort units or tasks according to `basis`.
    pub done: f64,
    /// Total amount, in effort units or tasks according to `basis`.
    pub total: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskKind {
    /// An owned, unfinished task is past its deadline.
    OverdueTask,
    /// An unfinished task is past its deadline and nobody owns it.
    UnassignedPastDeadline,
    FailedTask,
    /// A blocked, failed or cancelled task is holding up the tasks in `affected`.
    BlockedChain,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskSeverity {
    Low,
    Medium,
    High,
}

/// A problem visible in the data. Never an opinion: each risk names the task that shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Risk {
    pub kind: RiskKind,
    pub severity: RiskSeverity,
    /// The task at the root of the risk.
    pub task: TaskId,
    /// Other tasks that suffer from it (for blocked chains: everything stalled downstream).
    pub affected: Vec<TaskId>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectProgress {
    pub project: ProjectId,
    pub counts: TaskCounts,
    /// `None` when there is nothing to measure: no tasks, or every task cancelled.
    /// A project without tasks is neither 0% nor 100% done.
    pub completion: Option<Completion>,
    /// Most severe first.
    pub risks: Vec<Risk>,
    pub computed_at: DateTime<Utc>,
}

impl ProjectProgress {
    pub fn percent_complete(&self) -> Option<f64> {
        self.completion.map(|c| c.percent)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompanyTaskStats {
    pub company: CompanyId,
    pub counts: TaskCounts,
    pub completion: Option<Completion>,
    /// Ready tasks nobody owns: the scheduler's queue.
    pub ready_unassigned: usize,
    /// Every project status is present, zero included.
    pub projects_by_status: BTreeMap<ProjectStatus, usize>,
    pub computed_at: DateTime<Utc>,
}

/// What one employee currently has on their plate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EmployeeWorkload {
    pub employee: EmployeeId,
    /// Tasks occupying capacity: assigned + in_progress + reviewing + testing.
    pub active: u32,
    pub assigned: u32,
    pub in_progress: u32,
    pub reviewing: u32,
    pub testing: u32,
    pub waiting: u32,
    pub blocked: u32,
    /// On a human/manager hold: not occupying capacity until resumed.
    #[serde(default)]
    pub paused: u32,
    pub completed: u32,
    pub failed: u32,
    pub overdue: u32,
    /// Sum of estimates over the employee's unfinished tasks that have one.
    pub remaining_effort: f64,
    /// Unfinished tasks without an estimate (not reflected in `remaining_effort`).
    pub unestimated_open: u32,
}

/// Tally tasks by status, deadline and verification.
pub fn count_tasks<'a>(
    tasks: impl IntoIterator<Item = &'a Task>,
    now: DateTime<Utc>,
) -> TaskCounts {
    let mut c = TaskCounts {
        by_status: TaskStatus::ALL.into_iter().map(|s| (s, 0)).collect(),
        ..Default::default()
    };
    for t in tasks {
        c.total += 1;
        *c.by_status.entry(t.status).or_default() += 1;
        match t.status {
            TaskStatus::Completed => {
                c.completed += 1;
                if verification::is_verified(&t.spec, t.result.as_ref()) {
                    c.verified_completions += 1;
                } else {
                    c.unverified_completions += 1;
                }
            }
            TaskStatus::Cancelled => c.cancelled += 1,
            TaskStatus::Failed => c.failed += 1,
            TaskStatus::Blocked => c.blocked += 1,
            TaskStatus::Paused => c.paused += 1,
            s if s.is_active() => c.in_flight += 1,
            _ => {}
        }
        if !t.status.is_terminal() {
            c.remaining += 1;
        }
        if t.is_overdue(now) {
            c.overdue += 1;
        }
    }
    c
}

/// Completion ratio of a set of tasks.
///
/// * Cancelled tasks are not work and are left out.
/// * A task with live (non-cancelled) subtasks is represented by those
///   subtasks, so its effort is not counted twice.
/// * If every counted task has an effort estimate (and they sum to more than
///   zero) the ratio is effort-weighted; otherwise every task counts as one.
/// * Nothing to count => `None`.
pub fn completion<'a>(tasks: impl IntoIterator<Item = &'a Task>) -> Option<Completion> {
    let tasks: Vec<&Task> = tasks.into_iter().collect();
    let parents_with_live_children: HashSet<TaskId> = tasks
        .iter()
        .filter(|t| t.status != TaskStatus::Cancelled)
        .filter_map(|t| t.parent)
        .collect();
    let counted: Vec<&Task> = tasks
        .into_iter()
        .filter(|t| {
            t.status != TaskStatus::Cancelled && !parents_with_live_children.contains(&t.id)
        })
        .collect();
    if counted.is_empty() {
        return None;
    }
    let is_done = |t: &Task| t.status == TaskStatus::Completed;
    let efforts: Option<Vec<f64>> = counted.iter().map(|t| t.spec.estimated_effort).collect();
    let (basis, done, total) = match efforts {
        Some(e) if e.iter().sum::<f64>() > 0.0 => {
            let done = counted
                .iter()
                .zip(&e)
                .filter(|(t, _)| is_done(t))
                .map(|(_, e)| *e)
                .sum::<f64>();
            (ProgressBasis::Effort, done, e.iter().sum::<f64>())
        }
        _ => (
            ProgressBasis::TaskCount,
            counted.iter().filter(|t| is_done(t)).count() as f64,
            counted.len() as f64,
        ),
    };
    Some(Completion {
        percent: (done / total * 100.0).clamp(0.0, 100.0),
        basis,
        done,
        total,
    })
}

/// The full progress report for one project.
pub fn compute_project_progress(
    project: ProjectId,
    company_tasks: &[Task],
    graph: &DependencyGraph,
    now: DateTime<Utc>,
) -> ProjectProgress {
    let own = || company_tasks.iter().filter(|t| t.project == Some(project));
    ProjectProgress {
        project,
        counts: count_tasks(own(), now),
        completion: completion(own()),
        risks: project_risks(project, company_tasks, graph, now),
        computed_at: now,
    }
}

/// Per-employee load over the given tasks. Employees without tasks do not appear.
pub fn compute_employee_workload(tasks: &[Task], now: DateTime<Utc>) -> Vec<EmployeeWorkload> {
    let mut by_employee: BTreeMap<EmployeeId, EmployeeWorkload> = BTreeMap::new();
    for t in tasks {
        let Some(employee) = t.assignee else { continue };
        let w = by_employee
            .entry(employee)
            .or_insert_with(|| EmployeeWorkload {
                employee,
                active: 0,
                assigned: 0,
                in_progress: 0,
                reviewing: 0,
                testing: 0,
                waiting: 0,
                blocked: 0,
                paused: 0,
                completed: 0,
                failed: 0,
                overdue: 0,
                remaining_effort: 0.0,
                unestimated_open: 0,
            });
        match t.status {
            TaskStatus::Assigned => w.assigned += 1,
            TaskStatus::InProgress => w.in_progress += 1,
            TaskStatus::Reviewing => w.reviewing += 1,
            TaskStatus::Testing => w.testing += 1,
            TaskStatus::Waiting => w.waiting += 1,
            TaskStatus::Blocked => w.blocked += 1,
            TaskStatus::Paused => w.paused += 1,
            TaskStatus::Completed => w.completed += 1,
            TaskStatus::Failed => w.failed += 1,
            TaskStatus::Backlog
            | TaskStatus::Planned
            | TaskStatus::Ready
            | TaskStatus::Cancelled => {}
        }
        if t.status.is_active() {
            w.active += 1;
        }
        if t.is_overdue(now) {
            w.overdue += 1;
        }
        if !t.status.is_terminal() {
            match t.spec.estimated_effort {
                Some(e) => w.remaining_effort += e,
                None => w.unestimated_open += 1,
            }
        }
    }
    by_employee.into_values().collect()
}

impl TaskService {
    /// Progress of a project, computed from its tasks right now.
    pub async fn project_progress(&self, project: ProjectId) -> Result<ProjectProgress, TaskError> {
        let p = self.require_project(project).await?;
        let snapshot = self.snapshot(p.company).await?;
        let graph = snapshot.graph()?;
        Ok(compute_project_progress(
            project,
            &snapshot.tasks,
            &graph,
            self.now(),
        ))
    }

    /// Company-wide task statistics for dashboards.
    pub async fn company_task_stats(
        &self,
        company: CompanyId,
    ) -> Result<CompanyTaskStats, TaskError> {
        self.require_company(company).await?;
        let snapshot = self.snapshot(company).await?;
        let projects = self.projects().list_by_company(company).await?;
        let now = self.now();
        let mut projects_by_status: BTreeMap<ProjectStatus, usize> =
            ProjectStatus::ALL.into_iter().map(|s| (s, 0)).collect();
        for p in &projects {
            *projects_by_status.entry(p.status).or_default() += 1;
        }
        Ok(CompanyTaskStats {
            company,
            counts: count_tasks(&snapshot.tasks, now),
            completion: completion(&snapshot.tasks),
            ready_unassigned: snapshot
                .tasks
                .iter()
                .filter(|t| t.status == TaskStatus::Ready && t.assignee.is_none())
                .count(),
            projects_by_status,
            computed_at: now,
        })
    }

    /// Current load of every employee who owns at least one task, by employee id.
    pub async fn employee_workload(
        &self,
        company: CompanyId,
    ) -> Result<Vec<EmployeeWorkload>, TaskError> {
        self.require_company(company).await?;
        let snapshot = self.snapshot(company).await?;
        Ok(compute_employee_workload(&snapshot.tasks, self.now()))
    }
}

#[cfg(test)]
mod tests;
