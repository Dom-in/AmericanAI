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

/// Risks for one project, derived from its tasks and the company's dependency graph.
///
/// `company_tasks` must hold every task in `graph` (the project's own tasks
/// plus the rest of the company, so that a failure in another project that
/// stalls this one is still reported).
pub fn project_risks(
    project: ProjectId,
    company_tasks: &[Task],
    graph: &DependencyGraph,
    now: DateTime<Utc>,
) -> Vec<Risk> {
    let by_id: HashMap<TaskId, &Task> = company_tasks.iter().map(|t| (t.id, t)).collect();
    let in_project = |id: &TaskId| by_id.get(id).is_some_and(|t| t.project == Some(project));
    let open = |id: &TaskId| by_id.get(id).is_some_and(|t| !t.status.is_terminal());
    let mut risks = Vec::new();

    for t in company_tasks.iter().filter(|t| t.project == Some(project)) {
        if let Some(deadline) = t.deadline.filter(|_| t.is_overdue(now)) {
            let late = humanize(now - deadline);
            let risk = if t.assignee.is_none() {
                Risk {
                    kind: RiskKind::UnassignedPastDeadline,
                    severity: RiskSeverity::High,
                    task: t.id,
                    affected: Vec::new(),
                    message: format!(
                        "\"{}\" is {late} past its deadline and has no assignee ({})",
                        t.title, t.status
                    ),
                }
            } else {
                Risk {
                    kind: RiskKind::OverdueTask,
                    severity: if t.priority >= Priority::High {
                        RiskSeverity::High
                    } else {
                        RiskSeverity::Medium
                    },
                    task: t.id,
                    affected: Vec::new(),
                    message: format!("\"{}\" is {late} past its deadline ({})", t.title, t.status),
                }
            };
            risks.push(risk);
        }
        if t.status == TaskStatus::Failed {
            let why = t.result.as_ref().and_then(|r| r.failure.as_ref());
            let detail = why.map_or_else(String::new, |f| format!(": {}", f.message));
            let affected: Vec<TaskId> = graph.dependents(t.id).into_iter().filter(open).collect();
            risks.push(Risk {
                kind: RiskKind::FailedTask,
                severity: if affected.is_empty() {
                    RiskSeverity::Medium
                } else {
                    RiskSeverity::High
                },
                task: t.id,
                affected,
                message: format!("\"{}\" failed{detail}", t.title),
            });
        }
    }

    // Blocked chains, reported once per root cause rather than once per victim.
    for root in company_tasks {
        let broken = root.status.is_broken();
        let is_root = broken
            || (root.status == TaskStatus::Blocked
                && !graph.transitive_dependencies(root.id).iter().any(|d| {
                    by_id
                        .get(d)
                        .is_some_and(|t| t.status.is_broken() || t.status == TaskStatus::Blocked)
                }));
        if !is_root {
            continue;
        }
        let stalled: Vec<TaskId> = graph
            .transitive_dependents(root.id)
            .into_iter()
            .filter(open)
            .collect();
        let root_in_project = root.project == Some(project);
        let touches_project = stalled.iter().any(in_project)
            || (root_in_project && root.status == TaskStatus::Blocked);
        if !touches_project || (broken && stalled.is_empty()) {
            continue;
        }
        let why = root
            .status_reason
            .as_ref()
            .map_or_else(String::new, |r| format!(" ({})", r.message));
        let scope = if root_in_project {
            ""
        } else {
            " (outside this project)"
        };
        let message = if stalled.is_empty() {
            format!("\"{}\" is blocked{why}", root.title)
        } else {
            format!(
                "\"{}\"{scope} is {}{why} and holds up {} downstream task(s)",
                root.title,
                root.status,
                stalled.len()
            )
        };
        risks.push(Risk {
            kind: RiskKind::BlockedChain,
            severity: if stalled.len() >= 3 || broken {
                RiskSeverity::High
            } else {
                RiskSeverity::Medium
            },
            task: root.id,
            affected: stalled,
            message,
        });
    }

    risks.sort_by(|a, b| b.severity.cmp(&a.severity).then(a.task.cmp(&b.task)));
    risks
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

/// How a single task's progress was measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskProgressBasis {
    /// From the status alone: 100 when Completed, otherwise 0.
    Status,
    /// From the task's non-cancelled subtasks.
    Subtasks,
    /// From the share of acceptance criteria verified by passing evidence.
    Criteria,
}

/// Measured progress of one task. Derived from stored state every time; no
/// caller can set it. The worker's own words travel separately in
/// `self_reported_note` and take no part in the number.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskProgress {
    pub task: TaskId,
    /// 0.0 ..= 100.0, or `None` for a cancelled task (nothing to measure).
    pub percent: Option<f64>,
    pub basis: TaskProgressBasis,
    /// Units done and in total according to `basis`: completed subtasks of
    /// live subtasks, verified criteria of criteria, or 0/1 of 1 for `Status`.
    pub done: usize,
    pub total: usize,
    /// What the worker last said about its progress. A claim, not a measurement.
    pub self_reported_note: Option<ProgressNote>,
}

/// The progress rule for a single task, in order:
///
/// 1. Cancelled => `None`. Completed => 100 (`Status`).
/// 2. It has non-cancelled subtasks => the mean of their progress, computed
///    recursively by this same rule (`Subtasks`).
/// 3. It has acceptance criteria => verified criteria / criteria, capped at
///    99 because only the Completed status means done (`Criteria`).
/// 4. Otherwise => 0 (`Status`): with no subtasks and no criteria there is
///    nothing to measure before completion, and a number is not invented.
///
/// `children` maps a task id to its direct subtasks.
pub fn compute_task_progress(task: &Task, children: &HashMap<TaskId, Vec<&Task>>) -> TaskProgress {
    let note = task.progress_note.clone();
    let status_only = |percent: Option<f64>, done: usize| TaskProgress {
        task: task.id,
        percent,
        basis: TaskProgressBasis::Status,
        done,
        total: 1,
        self_reported_note: note.clone(),
    };
    match task.status {
        TaskStatus::Cancelled => return status_only(None, 0),
        TaskStatus::Completed => return status_only(Some(100.0), 1),
        _ => {}
    }
    let live: Vec<&Task> = children
        .get(&task.id)
        .into_iter()
        .flatten()
        .copied()
        .filter(|c| c.status != TaskStatus::Cancelled)
        .collect();
    if !live.is_empty() {
        let sum: f64 = live
            .iter()
            .map(|c| compute_task_progress(c, children).percent.unwrap_or(0.0))
            .sum();
        return TaskProgress {
            task: task.id,
            percent: Some((sum / live.len() as f64).clamp(0.0, 100.0)),
            basis: TaskProgressBasis::Subtasks,
            done: live
                .iter()
                .filter(|c| c.status == TaskStatus::Completed)
                .count(),
            total: live.len(),
            self_reported_note: note,
        };
    }
    let total = task.spec.acceptance_criteria.len();
    if total > 0 {
        let unverified = verification::unverified_criteria(&task.spec, task.result.as_ref()).len();
        let done = total - unverified;
        return TaskProgress {
            task: task.id,
            percent: Some((done as f64 / total as f64 * 100.0).min(99.0)),
            basis: TaskProgressBasis::Criteria,
            done,
            total,
            self_reported_note: note,
        };
    }
    status_only(Some(0.0), 0)
}

/// "3 days", "5 hours", "12 minutes".
fn humanize(d: chrono::Duration) -> String {
    let unit = |n: i64, name: &str| format!("{n} {name}{}", if n == 1 { "" } else { "s" });
    if d.num_days() >= 1 {
        unit(d.num_days(), "day")
    } else if d.num_hours() >= 1 {
        unit(d.num_hours(), "hour")
    } else {
        unit(d.num_minutes().max(1), "minute")
    }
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
mod tests {
    use super::*;
    use crate::graph::GraphNode;
    use crate::model::{
        Evidence, EvidenceKind, FailureCategory, FailureInfo, TaskResult, TaskSpec,
    };
    use chrono::Duration;

    struct World {
        company: CompanyId,
        project: ProjectId,
        tasks: Vec<Task>,
        edges: Vec<(TaskId, TaskId)>,
        now: DateTime<Utc>,
    }

    impl World {
        fn new() -> Self {
            Self {
                company: CompanyId::new(),
                project: ProjectId::new(),
                tasks: vec![],
                edges: vec![],
                now: Utc::now(),
            }
        }

        fn add(&mut self, title: &str, status: TaskStatus, effort: Option<f64>) -> TaskId {
            let id = TaskId::new();
            self.tasks.push(Task {
                id,
                company: self.company,
                project: Some(self.project),
                parent: None,
                department: None,
                assignee: None,
                title: title.into(),
                description: String::new(),
                priority: Priority::Normal,
                status,
                status_reason: None,
                spec: TaskSpec {
                    estimated_effort: effort,
                    ..Default::default()
                },
                result: None,
                deadline: None,
                created_at: self.now,
                updated_at: self.now,
                completed_at: None,
                milestone: None,
                category: Default::default(),
                phase: None,
                custom_status: None,
                responsible_manager: None,
                progress_note: None,
                started_at: None,
                status_changed_at: None,
                active_micros: 0,
                rank: 0,
                pause: None,
            });
            id
        }

        fn edit(&mut self, id: TaskId, f: impl FnOnce(&mut Task)) {
            f(self.tasks.iter_mut().find(|t| t.id == id).unwrap());
        }

        fn graph(&self) -> DependencyGraph {
            let nodes = self.tasks.iter().map(|t| GraphNode {
                id: t.id,
                company: t.company,
                status: t.status,
                effort: t.spec.estimated_effort,
            });
            DependencyGraph::from_parts(nodes, self.edges.iter().copied()).unwrap()
        }

        fn progress(&self) -> ProjectProgress {
            compute_project_progress(self.project, &self.tasks, &self.graph(), self.now)
        }
    }

    #[test]
    fn project_without_tasks_reports_no_percentage() {
        let w = World::new();
        let p = w.progress();
        assert_eq!(p.completion, None);
        assert_eq!(p.percent_complete(), None);
        assert_eq!(p.counts.total, 0);
        assert_eq!(p.counts.by_status.len(), TaskStatus::ALL.len());
        assert!(p.counts.by_status.values().all(|n| *n == 0));
        assert!(p.risks.is_empty());
    }

    #[test]
    fn project_with_only_cancelled_tasks_reports_no_percentage() {
        let mut w = World::new();
        w.add("dropped", TaskStatus::Cancelled, Some(3.0));
        let p = w.progress();
        assert_eq!(p.completion, None);
        assert_eq!(p.counts.cancelled, 1);
        assert_eq!(p.counts.remaining, 0);
    }

    #[test]
    fn percent_is_weighted_by_effort_when_every_task_is_estimated() {
        let mut w = World::new();
        w.add("big", TaskStatus::Completed, Some(8.0));
        w.add("small", TaskStatus::InProgress, Some(1.0));
        w.add("small2", TaskStatus::Backlog, Some(1.0));
        w.add("cancelled", TaskStatus::Cancelled, Some(100.0));
        let c = w.progress().completion.unwrap();
        assert_eq!(c.basis, ProgressBasis::Effort);
        assert_eq!((c.done, c.total), (8.0, 10.0));
        assert!((c.percent - 80.0).abs() < 1e-9);
    }

    #[test]
    fn percent_falls_back_to_task_count_when_an_estimate_is_missing() {
        let mut w = World::new();
        w.add("big", TaskStatus::Completed, Some(8.0));
        w.add("unknown", TaskStatus::InProgress, None);
        w.add("small", TaskStatus::Backlog, Some(1.0));
        w.add("failed", TaskStatus::Failed, Some(1.0));
        let c = w.progress().completion.unwrap();
        assert_eq!(c.basis, ProgressBasis::TaskCount);
        assert_eq!((c.done, c.total), (1.0, 4.0));
        assert!((c.percent - 25.0).abs() < 1e-9);
    }

    #[test]
    fn all_zero_estimates_fall_back_to_task_count() {
        let mut w = World::new();
        w.add("a", TaskStatus::Completed, Some(0.0));
        w.add("b", TaskStatus::Backlog, Some(0.0));
        let c = w.progress().completion.unwrap();
        assert_eq!(c.basis, ProgressBasis::TaskCount);
        assert!((c.percent - 50.0).abs() < 1e-9);
    }

    #[test]
    fn parents_are_represented_by_their_subtasks() {
        let mut w = World::new();
        let parent = w.add("epic", TaskStatus::InProgress, Some(10.0));
        let a = w.add("part a", TaskStatus::Completed, Some(6.0));
        let b = w.add("part b", TaskStatus::InProgress, Some(4.0));
        let dropped = w.add("part c", TaskStatus::Cancelled, Some(50.0));
        for id in [a, b, dropped] {
            w.edit(id, |t| t.parent = Some(parent));
        }
        let c = w.progress().completion.unwrap();
        assert_eq!(
            (c.done, c.total),
            (6.0, 10.0),
            "the parent's own 10 must not be added on top"
        );

        // A parent whose subtasks were all cancelled counts as itself again.
        w.edit(a, |t| t.status = TaskStatus::Cancelled);
        w.edit(b, |t| t.status = TaskStatus::Cancelled);
        let c = w.progress().completion.unwrap();
        assert_eq!((c.done, c.total), (0.0, 10.0));
    }

    #[test]
    fn counts_and_verification_are_tallied() {
        let mut w = World::new();
        let verified = w.add("verified", TaskStatus::Completed, None);
        w.edit(verified, |t| {
            t.spec.acceptance_criteria = vec!["works".into()];
            t.result = Some(TaskResult {
                evidence: vec![Evidence {
                    criterion_index: Some(0),
                    kind: EvidenceKind::Test,
                    description: "suite".into(),
                    passed: true,
                    verified_by: None,
                    reference: None,
                }],
                ..Default::default()
            });
        });
        w.add("claimed", TaskStatus::Completed, None);
        w.add("f", TaskStatus::Failed, None);
        w.add("b", TaskStatus::Blocked, None);
        w.add("r", TaskStatus::Reviewing, None);
        w.add("c", TaskStatus::Cancelled, None);
        let c = w.progress().counts;
        assert_eq!(c.total, 6);
        assert_eq!(
            (
                c.completed,
                c.verified_completions,
                c.unverified_completions
            ),
            (2, 1, 1)
        );
        assert_eq!(
            (c.failed, c.blocked, c.cancelled, c.in_flight),
            (1, 1, 1, 1)
        );
        assert_eq!(c.remaining, 3);
        assert_eq!(c.by_status[&TaskStatus::Completed], 2);
        assert_eq!(c.by_status[&TaskStatus::Ready], 0);
        assert_eq!(c.by_status.values().sum::<usize>(), c.total);
    }

    #[test]
    fn overdue_tasks_are_risks_and_unowned_ones_are_worse() {
        let mut w = World::new();
        let now = w.now;
        let owned = w.add("owned late", TaskStatus::InProgress, None);
        w.edit(owned, |t| {
            t.deadline = Some(now - Duration::days(2));
            t.assignee = Some(EmployeeId::new());
        });
        let orphan = w.add("orphan late", TaskStatus::Ready, None);
        w.edit(orphan, |t| t.deadline = Some(now - Duration::hours(3)));
        let done = w.add("done late", TaskStatus::Completed, None);
        w.edit(done, |t| t.deadline = Some(now - Duration::days(9)));
        let future = w.add("on time", TaskStatus::Ready, None);
        w.edit(future, |t| t.deadline = Some(now + Duration::days(1)));

        let p = w.progress();
        assert_eq!(p.counts.overdue, 2);
        assert_eq!(p.risks.len(), 2);
        assert_eq!(
            p.risks[0].kind,
            RiskKind::UnassignedPastDeadline,
            "most severe first"
        );
        assert_eq!(p.risks[0].task, orphan);
        assert!(
            p.risks[0].message.contains("3 hours"),
            "{}",
            p.risks[0].message
        );
        assert_eq!(p.risks[1].kind, RiskKind::OverdueTask);
        assert_eq!(p.risks[1].severity, RiskSeverity::Medium);
        assert!(p.risks[1].message.contains("2 days"));
    }

    #[test]
    fn failed_task_and_its_blocked_chain_are_reported_once() {
        let mut w = World::new();
        let root = w.add("schema", TaskStatus::Failed, None);
        w.edit(root, |t| {
            t.result = Some(TaskResult {
                failure: Some(FailureInfo {
                    category: FailureCategory::Tool,
                    message: "migration tool crashed".into(),
                }),
                ..Default::default()
            })
        });
        let mid = w.add("api", TaskStatus::Blocked, None);
        let leaf = w.add("ui", TaskStatus::Planned, None);
        w.add("unrelated", TaskStatus::Ready, None);
        w.edges = vec![(mid, root), (leaf, mid)];

        let p = w.progress();
        let failed: Vec<&Risk> = p
            .risks
            .iter()
            .filter(|r| r.kind == RiskKind::FailedTask)
            .collect();
        assert_eq!(failed.len(), 1);
        assert_eq!(failed[0].affected, vec![mid]);
        assert_eq!(failed[0].severity, RiskSeverity::High);
        assert!(failed[0].message.contains("migration tool crashed"));

        let chains: Vec<&Risk> = p
            .risks
            .iter()
            .filter(|r| r.kind == RiskKind::BlockedChain)
            .collect();
        assert_eq!(
            chains.len(),
            1,
            "the blocked middle task is a victim, not a second root: {chains:?}"
        );
        assert_eq!(chains[0].task, root);
        assert_eq!(chains[0].affected, vec![mid, leaf]);
        assert!(chains[0].message.contains("2 downstream"));
    }

    #[test]
    fn manually_blocked_task_is_a_chain_root_even_alone() {
        let mut w = World::new();
        let blocked = w.add("await legal", TaskStatus::Blocked, None);
        w.edit(blocked, |t| {
            t.status_reason = Some(crate::model::StatusReason::manual("waiting for counsel"))
        });
        let p = w.progress();
        assert_eq!(p.risks.len(), 1);
        assert_eq!(p.risks[0].kind, RiskKind::BlockedChain);
        assert!(p.risks[0].message.contains("waiting for counsel"));
        assert!(p.risks[0].affected.is_empty());
    }

    #[test]
    fn failure_in_another_project_that_stalls_this_one_is_reported() {
        let mut w = World::new();
        let foreign = w.add("shared infra", TaskStatus::Cancelled, None);
        w.edit(foreign, |t| t.project = Some(ProjectId::new()));
        let ours = w.add("deploy", TaskStatus::Blocked, None);
        w.edges = vec![(ours, foreign)];
        let p = w.progress();
        assert_eq!(
            p.counts.total, 1,
            "the foreign task is not counted in this project"
        );
        assert_eq!(p.risks.len(), 1);
        assert_eq!(p.risks[0].task, foreign);
        assert_eq!(p.risks[0].affected, vec![ours]);
        assert!(p.risks[0].message.contains("outside this project"));
    }

    #[test]
    fn cancelled_task_nobody_depends_on_is_not_a_risk() {
        let mut w = World::new();
        w.add("dropped", TaskStatus::Cancelled, None);
        w.add("fine", TaskStatus::Ready, None);
        assert!(w.progress().risks.is_empty());
    }

    #[test]
    fn employee_workload_is_tallied_per_owner() {
        let mut w = World::new();
        let now = w.now;
        let (alice, bob) = (EmployeeId::new(), EmployeeId::new());
        for (title, status, effort, who) in [
            ("a1", TaskStatus::InProgress, Some(3.0), alice),
            ("a2", TaskStatus::Assigned, None, alice),
            ("a3", TaskStatus::Completed, Some(5.0), alice),
            ("a4", TaskStatus::Blocked, Some(2.0), alice),
            ("b1", TaskStatus::Testing, Some(1.0), bob),
            ("b2", TaskStatus::Failed, None, bob),
        ] {
            let id = w.add(title, status, effort);
            w.edit(id, |t| t.assignee = Some(who));
        }
        w.add("nobody", TaskStatus::Ready, Some(9.0));
        let first = w.tasks[0].id;
        w.edit(first, |t| t.deadline = Some(now - Duration::minutes(5)));

        let load = compute_employee_workload(&w.tasks, now);
        assert_eq!(load.len(), 2);
        let a = load.iter().find(|l| l.employee == alice).unwrap();
        assert_eq!(
            (
                a.active,
                a.in_progress,
                a.assigned,
                a.blocked,
                a.completed,
                a.overdue
            ),
            (2, 1, 1, 1, 1, 1)
        );
        assert_eq!(a.remaining_effort, 5.0);
        assert_eq!(a.unestimated_open, 1);
        let b = load.iter().find(|l| l.employee == bob).unwrap();
        assert_eq!(
            (b.active, b.testing, b.failed, b.unestimated_open),
            (1, 1, 1, 1)
        );
        assert_eq!(b.remaining_effort, 1.0);
    }
}
