//! Department, project and period reporting for the dashboards.
//!
//! Every figure is computed from stored records at the moment of the call:
//! task rows, the status history and the time accumulators. Nothing is
//! cached and nothing can be set by a caller.

use super::TaskService;
use crate::error::TaskError;
use crate::history::StatusHistoryEntry;
use crate::milestone::{MilestoneProgress, compute_milestone_progress};
use crate::model::{FailureCategory, Project, Task};
use crate::progress::{
    Completion, EmployeeWorkload, ProjectProgress, TaskCounts, completion,
    compute_employee_workload, compute_project_progress, count_tasks,
};
use crate::repo::TaskFilter;
use crate::status::TaskStatus;
use aai_core::id::{CompanyId, DepartmentId, ProjectId, TaskId};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

/// How one department's work stands.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DepartmentProgress {
    /// `None` collects the tasks that belong to no department.
    pub department: Option<DepartmentId>,
    pub counts: TaskCounts,
    /// `None` when the department has nothing to measure.
    pub completion: Option<Completion>,
    /// Unfinished tasks past their deadline.
    pub overdue: usize,
    pub blocked: usize,
    /// Whether the department is behind, by the rule on
    /// [`compute_department_progress`]. Each reason names the data behind it.
    pub behind: bool,
    pub behind_reasons: Vec<String>,
}

/// Per-department progress over a set of tasks.
///
/// Every department in `departments` appears, with zero counts if it has no
/// tasks; tasks without a department are grouped under `None` (last) when
/// there are any.
///
/// The `behind` rule uses only counts from the data. A department is behind
/// when at least one of these holds:
/// 1. it has an unfinished task past its deadline;
/// 2. it has remaining work and more than half of it is stalled, i.e.
///    Blocked or Failed (paused work is a deliberate hold and does not count).
pub fn compute_department_progress(
    departments: &[DepartmentId],
    tasks: &[Task],
    now: DateTime<Utc>,
) -> Vec<DepartmentProgress> {
    let mut groups: BTreeMap<DepartmentId, Vec<&Task>> =
        departments.iter().map(|d| (*d, Vec::new())).collect();
    let mut homeless: Vec<&Task> = Vec::new();
    for t in tasks {
        match t.department {
            Some(d) => groups.entry(d).or_default().push(t),
            None => homeless.push(t),
        }
    }
    let measure = |department: Option<DepartmentId>, own: &[&Task]| {
        let counts = count_tasks(own.iter().copied(), now);
        let stalled = counts.blocked + counts.failed;
        let mut reasons = Vec::new();
        if counts.overdue > 0 {
            reasons.push(format!(
                "{} unfinished task(s) past their deadline",
                counts.overdue
            ));
        }
        if counts.remaining > 0 && stalled * 2 > counts.remaining {
            reasons.push(format!(
                "{stalled} of {} remaining task(s) are blocked or failed",
                counts.remaining
            ));
        }
        DepartmentProgress {
            department,
            completion: completion(own.iter().copied()),
            overdue: counts.overdue,
            blocked: counts.blocked,
            behind: !reasons.is_empty(),
            behind_reasons: reasons,
            counts,
        }
    };
    let mut out: Vec<DepartmentProgress> = groups
        .iter()
        .map(|(d, own)| measure(Some(*d), own))
        .collect();
    if !homeless.is_empty() {
        out.push(measure(None, &homeless));
    }
    out
}

/// Everything a project page shows, in one consistent read.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectDashboard {
    pub project: Project,
    pub progress: ProjectProgress,
    /// The project's milestones in roadmap order, with progress.
    pub milestones: Vec<MilestoneProgress>,
    /// Only departments that have tasks in this project.
    pub by_department: Vec<DepartmentProgress>,
    /// Load per assignee over this project's tasks.
    pub by_assignee: Vec<EmployeeWorkload>,
    /// Unfinished tasks of the project nobody owns.
    pub unassigned_open: usize,
    /// The latest status changes among the project's tasks, newest first.
    pub recent_changes: Vec<StatusHistoryEntry>,
    pub computed_at: DateTime<Utc>,
}

/// A reporting period: `from` inclusive, `to` exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportRange {
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
}

impl ReportRange {
    pub fn new(from: DateTime<Utc>, to: DateTime<Utc>) -> Self {
        Self { from, to }
    }

    /// The `days` days ending at `to`.
    pub fn last_days(days: i64, to: DateTime<Utc>) -> Self {
        Self {
            from: to - Duration::days(days),
            to,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DayCount {
    /// UTC calendar day.
    pub date: NaiveDate,
    pub completed: usize,
}

/// What happened in a period, counted from the status history.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskReports {
    pub company: CompanyId,
    pub range: ReportRange,
    /// Tasks completed per UTC day; every day of the range is present.
    pub completed_per_day: Vec<DayCount>,
    pub completed_total: usize,
    /// Entries into Failed by the failure category recorded at that moment.
    /// Every category is present, zero included.
    pub failures_by_category: BTreeMap<FailureCategory, usize>,
    pub failures_total: usize,
    /// Mean seconds from `started_at` to completion over the tasks completed
    /// in the range that have a recorded start. Wall-clock: waiting, blocked
    /// and paused time in between is included. `None` without samples.
    pub average_cycle_seconds: Option<f64>,
    /// Mean seconds actually spent in work statuses over the same tasks.
    pub average_active_seconds: Option<f64>,
    /// How many tasks the two averages are over.
    pub cycle_time_samples: usize,
    /// Failed tasks put back in play (Failed -> Ready/Assigned): events and distinct tasks.
    pub reopened: usize,
    pub reopened_tasks: usize,
    /// Work sent back from review or testing (Reviewing/Testing -> InProgress):
    /// events and distinct tasks.
    pub rework: usize,
    pub reworked_tasks: usize,
    pub computed_at: DateTime<Utc>,
}

const MAX_REPORT_DAYS: i64 = 366;
const RECENT_CHANGES: i64 = 25;

impl TaskService {
    /// Progress, overdue and blocked work per department, with a data-derived
    /// `behind` flag (rule: [`compute_department_progress`]).
    pub async fn department_progress(
        &self,
        company: CompanyId,
    ) -> Result<Vec<DepartmentProgress>, TaskError> {
        self.require_company(company).await?;
        let departments = self.refs().department_ids(company).await?;
        let tasks = self.tasks().list(&TaskFilter::company(company)).await?;
        Ok(compute_department_progress(
            &departments,
            &tasks,
            self.now(),
        ))
    }

    /// One project's dashboard: progress and risks, milestones, breakdowns by
    /// department and assignee, and the latest status changes.
    pub async fn project_dashboard(
        &self,
        project: ProjectId,
    ) -> Result<ProjectDashboard, TaskError> {
        let p = self.require_project(project).await?;
        let now = self.now();
        let snapshot = self.snapshot(p.company).await?;
        let graph = snapshot.graph()?;
        let progress = compute_project_progress(project, &snapshot.tasks, &graph, now);
        let own: Vec<Task> = snapshot
            .tasks
            .iter()
            .filter(|t| t.project == Some(project))
            .cloned()
            .collect();
        let milestones = self
            .milestones()
            .list(p.company, Some(project))
            .await?
            .into_iter()
            .map(|record| {
                let id = record.id;
                let attached: Vec<&Task> = own.iter().filter(|t| t.milestone == Some(id)).collect();
                compute_milestone_progress(record, &attached, now)
            })
            .collect();
        Ok(ProjectDashboard {
            by_department: compute_department_progress(&[], &own, now),
            by_assignee: compute_employee_workload(&own, now),
            unassigned_open: own
                .iter()
                .filter(|t| !t.status.is_terminal() && t.assignee.is_none())
                .count(),
            recent_changes: self
                .history()
                .recent_for_project(project, RECENT_CHANGES)
                .await?,
            milestones,
            progress,
            project: p,
            computed_at: now,
        })
    }

    /// Period report for a company: completions per day, failures by
    /// category, cycle time, and reopen/rework counts. The range may span at
    /// most 366 days.
    pub async fn reports(
        &self,
        company: CompanyId,
        range: ReportRange,
    ) -> Result<TaskReports, TaskError> {
        self.require_company(company).await?;
        if range.to <= range.from {
            return Err(TaskError::invalid(
                "a report range must end after it starts",
            ));
        }
        if range.to - range.from > Duration::days(MAX_REPORT_DAYS) {
            return Err(TaskError::invalid(format!(
                "a report range may span at most {MAX_REPORT_DAYS} days"
            )));
        }
        let entries = self
            .history()
            .for_company_between(company, range.from, range.to)
            .await?;
        // Only the timing of the tasks completed in the range is needed.
        let timing: HashMap<TaskId, (Option<DateTime<Utc>>, i64)> = self
            .tasks()
            .completion_timing(company, range.from, range.to)
            .await?
            .into_iter()
            .map(|(id, started, active)| (id, (started, active)))
            .collect();

        let mut per_day: BTreeMap<NaiveDate, usize> = BTreeMap::new();
        let last_day = (range.to - Duration::microseconds(1)).date_naive();
        let mut day = range.from.date_naive();
        while day <= last_day {
            per_day.insert(day, 0);
            match day.succ_opt() {
                Some(next) => day = next,
                None => break,
            }
        }
        let mut failures_by_category: BTreeMap<FailureCategory, usize> =
            FailureCategory::ALL.into_iter().map(|c| (c, 0)).collect();
        let (mut cycle_micros, mut active_micros, mut samples) = (0i64, 0i64, 0usize);
        let (mut reopened, mut rework) = (0usize, 0usize);
        let mut reopened_tasks: HashSet<TaskId> = HashSet::new();
        let mut reworked_tasks: HashSet<TaskId> = HashSet::new();
        for e in &entries {
            match (e.from, e.to) {
                (_, TaskStatus::Completed) => {
                    *per_day.entry(e.at.date_naive()).or_default() += 1;
                    if let Some(&(Some(started), task_active)) = timing.get(&e.task) {
                        cycle_micros = cycle_micros.saturating_add(
                            (e.at - started).num_microseconds().unwrap_or(0).max(0),
                        );
                        active_micros = active_micros.saturating_add(task_active);
                        samples += 1;
                    }
                }
                (_, TaskStatus::Failed) => {
                    let category = e.failure_category.unwrap_or(FailureCategory::Unknown);
                    *failures_by_category.entry(category).or_default() += 1;
                }
                (Some(TaskStatus::Failed), TaskStatus::Ready | TaskStatus::Assigned) => {
                    reopened += 1;
                    reopened_tasks.insert(e.task);
                }
                (Some(TaskStatus::Reviewing | TaskStatus::Testing), TaskStatus::InProgress) => {
                    rework += 1;
                    reworked_tasks.insert(e.task);
                }
                _ => {}
            }
        }
        let mean = |total: i64| (samples > 0).then(|| total as f64 / 1_000_000.0 / samples as f64);
        Ok(TaskReports {
            company,
            range,
            completed_total: per_day.values().sum(),
            completed_per_day: per_day
                .into_iter()
                .map(|(date, completed)| DayCount { date, completed })
                .collect(),
            failures_total: failures_by_category.values().sum(),
            failures_by_category,
            average_cycle_seconds: mean(cycle_micros),
            average_active_seconds: mean(active_micros),
            cycle_time_samples: samples,
            reopened,
            reopened_tasks: reopened_tasks.len(),
            rework,
            reworked_tasks: reworked_tasks.len(),
            computed_at: self.now(),
        })
    }
}
