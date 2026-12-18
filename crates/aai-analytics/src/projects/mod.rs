//! Project figures: progress strictly from task state, burn charts from
//! recorded timestamps, milestones, cost to date, rule-based risk, throughput
//! and - only with enough history - a labelled forecast.

pub mod risk;

use crate::error::{AnalyticsError, AnalyticsResult};
use crate::filter::{Filter, Page, Paged};
use crate::measured::{Coverage, Measured};
use crate::projection::{Projection, forecast_weeks_remaining};
use crate::range::{Bucket, BucketSpan, Range, RangePreset, TimeRange, UtcOffset};
use crate::resources::usage::{self, UsageFigures};
use crate::sql::{Sql, get_opt_f64, get_opt_string, get_opt_ts, get_string, get_ts, get_u64};
use aai_core::id::ProjectId;
use chrono::{DateTime, Duration, Utc};
use risk::{RiskAssessment, RiskDependency, RiskInput, RiskMilestone, RiskTask};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::collections::{BTreeMap, HashMap, HashSet};

/// How many complete weeks of throughput are shown and used for a forecast.
pub const THROUGHPUT_WEEKS: usize = 12;

/// What a completion percentage was measured in. Mirrors
/// `aai_tasks::progress::ProgressBasis`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgressBasis {
    /// Weighted by `spec.estimated_effort`; every counted task had an estimate.
    Effort,
    /// Plain task count, because at least one counted task had no estimate.
    TaskCount,
}

/// Completion ratio and how it was measured. Mirrors
/// `aai_tasks::progress::Completion`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Completion {
    /// 0.0 ..= 100.0
    pub percent: f64,
    pub basis: ProgressBasis,
    pub done: f64,
    pub total: f64,
}

/// Task tallies. Mirrors `aai_tasks::progress::TaskCounts` except for the
/// verified/unverified completion split, which needs the task crate's
/// evidence rules and is not re-implemented here.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TaskCounts {
    pub total: u64,
    pub by_status: BTreeMap<String, u64>,
    pub completed: u64,
    /// Neither completed nor cancelled (failed tasks are remaining work).
    pub remaining: u64,
    pub failed: u64,
    pub blocked: u64,
    pub cancelled: u64,
    /// assigned, in_progress, reviewing or testing
    pub in_flight: u64,
    /// Not finished and past the deadline.
    pub overdue: u64,
}

/// The slice of a task that progress needs.
#[derive(Debug, Clone, PartialEq)]
pub struct ProgressTask {
    pub id: String,
    pub parent: Option<String>,
    pub status: String,
    pub effort: Option<f64>,
    pub deadline: Option<DateTime<Utc>>,
}

/// Completion of a set of tasks, by exactly the rules of
/// `aai_tasks::progress::completion`:
///
/// * cancelled tasks are not work and are left out;
/// * a task with live (non-cancelled) subtasks is represented by them;
/// * effort-weighted when every counted task has an estimate summing to more
///   than zero, otherwise every task counts as one;
/// * nothing to count => `None` (a project without tasks is neither 0% nor
///   100% done).
pub fn completion(tasks: &[ProgressTask]) -> Option<Completion> {
    let parents_with_live_children: HashSet<&str> = tasks
        .iter()
        .filter(|t| t.status != "cancelled")
        .filter_map(|t| t.parent.as_deref())
        .collect();
    let counted: Vec<&ProgressTask> = tasks
        .iter()
        .filter(|t| t.status != "cancelled" && !parents_with_live_children.contains(t.id.as_str()))
        .collect();
    if counted.is_empty() {
        return None;
    }
    let is_done = |t: &ProgressTask| t.status == "completed";
    let efforts: Option<Vec<f64>> = counted.iter().map(|t| t.effort).collect();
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

pub fn count_tasks(tasks: &[ProgressTask], now: DateTime<Utc>) -> TaskCounts {
    let mut c = TaskCounts::default();
    for t in tasks {
        c.total += 1;
        *c.by_status.entry(t.status.clone()).or_default() += 1;
        match t.status.as_str() {
            "completed" => c.completed += 1,
            "cancelled" => c.cancelled += 1,
            "failed" => c.failed += 1,
            "blocked" => c.blocked += 1,
            "assigned" | "in_progress" | "reviewing" | "testing" => c.in_flight += 1,
            _ => {}
        }
        if !matches!(t.status.as_str(), "completed" | "cancelled") {
            c.remaining += 1;
            if t.deadline.is_some_and(|d| d < now) {
                c.overdue += 1;
            }
        }
    }
    c
}

fn measured_completion(tasks: &[ProgressTask]) -> Measured<Completion> {
    match completion(tasks) {
        Some(c) => Measured::computed(c, tasks.len() as u64, "tasks"),
        None if tasks.is_empty() => {
            Measured::unknown_with("the project has no tasks", Coverage::none("tasks"))
        }
        None => Measured::unknown_with(
            "every task of the project is cancelled",
            Coverage::new(0, tasks.len() as u64, "tasks"),
        ),
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MilestoneStatus {
    pub id: String,
    pub name: String,
    pub phase: Option<String>,
    pub due_date: Option<DateTime<Utc>>,
    pub reached_at: Option<DateTime<Utc>>,
    pub first_reached_at: Option<DateTime<Utc>>,
    /// Due date passed and not reached.
    pub overdue: bool,
    pub counts: Measured<TaskCounts>,
    pub completion: Measured<Completion>,
}

/// One point of a burn-up / burn-down chart, as of the end of the bucket (or
/// as of now for the bucket in progress).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BurnPoint {
    pub bucket: BucketSpan,
    /// The bucket has not ended yet: the values are as of now.
    pub partial: bool,
    /// Tasks created and not cancelled by then (burn-up scope line).
    pub scope: u64,
    /// Tasks completed by then (burn-up progress line).
    pub completed: u64,
    /// `scope - completed` (burn-down line).
    pub remaining: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BurnChart {
    /// Buckets up to now; future buckets are not invented.
    pub points: Vec<BurnPoint>,
    /// Unit of every line: tasks (not effort), all tasks of the project
    /// including parent tasks.
    pub unit: String,
    /// Cancelled tasks whose cancellation time is not recorded; they are left
    /// out of the scope line entirely.
    pub cancelled_without_time: u64,
    pub basis: Measured<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThroughputPoint {
    pub week: BucketSpan,
    /// The week is still running.
    pub partial: bool,
    pub completed: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectReport {
    pub project_id: String,
    pub company_id: String,
    pub name: String,
    /// `projects.status`
    pub status: String,
    pub created_at: DateTime<Utc>,
    pub counts: Measured<TaskCounts>,
    pub completion: Measured<Completion>,
    pub milestones: Vec<MilestoneStatus>,
    /// All recorded requests made for the project's tasks, whenever made.
    pub usage_to_date: UsageFigures,
    /// Tasks of the project with no usage record at all (their model cost, if
    /// any, is not attributable).
    pub tasks_without_usage: Measured<u64>,
    pub risk: RiskAssessment,
    /// Completions per week, oldest first; the last point is the running week.
    pub throughput: Vec<ThroughputPoint>,
    /// Weeks until the remaining tasks are completed. A projection.
    pub forecast: Projection,
}

/// A row of the Projects screen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectSummary {
    pub project_id: String,
    pub name: String,
    pub status: String,
    pub counts: Measured<TaskCounts>,
    pub completion: Measured<Completion>,
    pub cost_to_date_usd: Measured<f64>,
    pub risk_status: risk::RiskStatus,
    pub findings: u64,
    /// The most severe finding, if any.
    pub top_finding: Option<String>,
}

struct TaskRow {
    progress: ProgressTask,
    title: String,
    assigned: bool,
    priority: String,
    created_at: DateTime<Utc>,
    completed_at: Option<DateTime<Utc>>,
    status_changed_at: Option<DateTime<Utc>>,
    status_reason: Option<String>,
    budget_usd: Option<f64>,
    milestone_id: Option<String>,
}

struct ProjectRow {
    id: String,
    company_id: String,
    name: String,
    status: String,
    created_at: DateTime<Utc>,
}

async fn load_project(pool: &SqlitePool, project: ProjectId) -> AnalyticsResult<ProjectRow> {
    let mut sql =
        Sql::new("SELECT id, company_id, name, status, created_at FROM projects WHERE id = ?");
    sql.bind(project.to_string());
    let rows = sql.fetch_all(pool).await?;
    let r = rows.first().ok_or_else(|| AnalyticsError::NotFound {
        entity: "project",
        id: project.to_string(),
    })?;
    Ok(ProjectRow {
        id: get_string(r, "id")?,
        company_id: get_string(r, "company_id")?,
        name: get_string(r, "name")?,
        status: get_string(r, "status")?,
        created_at: get_ts(r, "created_at", "projects")?,
    })
}

async fn load_tasks(pool: &SqlitePool, project_id: &str) -> AnalyticsResult<Vec<TaskRow>> {
    let mut sql = Sql::new(
        "SELECT t.id, t.parent_id, t.status, t.title, t.assignee_id, t.priority, t.deadline,
                t.created_at, t.completed_at, t.status_changed_at, t.milestone_id,
                CAST(CASE WHEN json_valid(t.spec) THEN json_extract(t.spec, '$.estimated_effort') END AS REAL) AS effort,
                CAST(CASE WHEN json_valid(t.spec) THEN json_extract(t.spec, '$.budget_usd') END AS REAL) AS budget,
                CASE WHEN json_valid(t.status_reason) THEN json_extract(t.status_reason, '$.message') END AS reason
         FROM tasks t WHERE t.project_id = ?",
    );
    sql.bind(project_id);
    let rows = sql.fetch_all(pool).await?;
    rows.iter()
        .map(|r| {
            Ok(TaskRow {
                progress: ProgressTask {
                    id: get_string(r, "id")?,
                    parent: get_opt_string(r, "parent_id")?,
                    status: get_string(r, "status")?,
                    effort: get_opt_f64(r, "effort")?,
                    deadline: get_opt_ts(r, "deadline", "tasks")?,
                },
                title: get_string(r, "title")?,
                assigned: get_opt_string(r, "assignee_id")?.is_some(),
                priority: get_string(r, "priority")?,
                created_at: get_ts(r, "created_at", "tasks")?,
                completed_at: get_opt_ts(r, "completed_at", "tasks")?,
                status_changed_at: get_opt_ts(r, "status_changed_at", "tasks")?,
                status_reason: get_opt_string(r, "reason")?,
                budget_usd: get_opt_f64(r, "budget")?,
                milestone_id: get_opt_string(r, "milestone_id")?,
            })
        })
        .collect()
}

/// Known model cost per task of the project (tasks with at least one costed request).
async fn task_costs(
    pool: &SqlitePool,
    project_id: &str,
) -> AnalyticsResult<HashMap<String, Option<f64>>> {
    let mut sql = Sql::new(
        "SELECT u.task_id, TOTAL(u.cost_usd) AS cost, SUM(u.cost_usd IS NOT NULL) AS known
         FROM model_usage u JOIN tasks t ON t.id = u.task_id
         WHERE t.project_id = ? GROUP BY u.task_id",
    );
    sql.bind(project_id);
    let rows = sql.fetch_all(pool).await?;
    rows.iter()
        .map(|r| {
            let known = get_u64(r, "known")?;
            let cost = get_opt_f64(r, "cost")?.filter(|_| known > 0);
            Ok((get_string(r, "task_id")?, cost))
        })
        .collect()
}

async fn load_dependencies(
    pool: &SqlitePool,
    project_id: &str,
) -> AnalyticsResult<Vec<RiskDependency>> {
    let mut sql = Sql::new(
        "SELECT d.task_id, d.depends_on_id, dep.title AS dep_title, dep.status AS dep_status
         FROM task_dependencies d
         JOIN tasks t ON t.id = d.task_id
         JOIN tasks dep ON dep.id = d.depends_on_id
         LEFT JOIN task_dependency_overrides o
                ON o.task_id = d.task_id AND o.depends_on_id = d.depends_on_id
         WHERE t.project_id = ? AND o.task_id IS NULL",
    );
    sql.bind(project_id);
    let rows = sql.fetch_all(pool).await?;
    rows.iter()
        .map(|r| {
            Ok(RiskDependency {
                task_id: get_string(r, "task_id")?,
                depends_on_id: get_string(r, "depends_on_id")?,
                depends_on_title: get_string(r, "dep_title")?,
                depends_on_status: get_string(r, "dep_status")?,
            })
        })
        .collect()
}

struct MilestoneRow {
    id: String,
    name: String,
    phase: Option<String>,
    due_date: Option<DateTime<Utc>>,
    reached_at: Option<DateTime<Utc>>,
    first_reached_at: Option<DateTime<Utc>>,
}

async fn load_milestones(
    pool: &SqlitePool,
    project_id: &str,
) -> AnalyticsResult<Vec<MilestoneRow>> {
    let mut sql = Sql::new(
        "SELECT id, name, phase, due_date, reached_at, first_reached_at
         FROM task_milestones WHERE project_id = ? ORDER BY sort_order, created_at, id",
    );
    sql.bind(project_id);
    let rows = sql.fetch_all(pool).await?;
    rows.iter()
        .map(|r| {
            Ok(MilestoneRow {
                id: get_string(r, "id")?,
                name: get_string(r, "name")?,
                phase: get_opt_string(r, "phase")?,
                due_date: get_opt_ts(r, "due_date", "task_milestones")?,
                reached_at: get_opt_ts(r, "reached_at", "task_milestones")?,
                first_reached_at: get_opt_ts(r, "first_reached_at", "task_milestones")?,
            })
        })
        .collect()
}

/// Latest recorded status change of any task of the project, and the time
/// each cancelled task was cancelled.
async fn history_facts(
    pool: &SqlitePool,
    project_id: &str,
) -> AnalyticsResult<(Option<DateTime<Utc>>, HashMap<String, DateTime<Utc>>)> {
    let mut sql = Sql::new(
        "SELECT h.task_id, h.to_status, h.at FROM task_status_history h
         JOIN tasks t ON t.id = h.task_id WHERE t.project_id = ? ORDER BY h.seq",
    );
    sql.bind(project_id);
    let rows = sql.fetch_all(pool).await?;
    let mut last: Option<DateTime<Utc>> = None;
    let mut cancelled: HashMap<String, DateTime<Utc>> = HashMap::new();
    for r in &rows {
        let at = get_ts(r, "at", "task_status_history")?;
        last = Some(last.map_or(at, |l| l.max(at)));
        if get_string(r, "to_status")? == "cancelled" {
            cancelled.insert(get_string(r, "task_id")?, at);
        }
    }
    Ok((last, cancelled))
}

fn risk_input(
    project: &ProjectRow,
    tasks: &[TaskRow],
    costs: &HashMap<String, Option<f64>>,
    dependencies: Vec<RiskDependency>,
    milestones: &[MilestoneRow],
    last_status_change: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> RiskInput {
    RiskInput {
        project_status: project.status.clone(),
        tasks: tasks
            .iter()
            .map(|t| RiskTask {
                id: t.progress.id.clone(),
                title: t.title.clone(),
                status: t.progress.status.clone(),
                assigned: t.assigned,
                priority: t.priority.clone(),
                deadline: t.progress.deadline,
                status_since: t.status_changed_at,
                status_reason: t.status_reason.clone(),
                budget_usd: t.budget_usd,
                known_cost_usd: costs.get(&t.progress.id).copied().flatten(),
            })
            .collect(),
        dependencies,
        milestones: milestones
            .iter()
            .map(|m| RiskMilestone {
                id: m.id.clone(),
                name: m.name.clone(),
                due_date: m.due_date,
                reached_at: m.reached_at,
            })
            .collect(),
        last_status_change,
        now,
    }
}

fn milestone_statuses(
    milestones: Vec<MilestoneRow>,
    tasks: &[TaskRow],
    now: DateTime<Utc>,
) -> Vec<MilestoneStatus> {
    milestones
        .into_iter()
        .map(|m| {
            let own: Vec<ProgressTask> = tasks
                .iter()
                .filter(|t| t.milestone_id.as_deref() == Some(m.id.as_str()))
                .map(|t| t.progress.clone())
                .collect();
            MilestoneStatus {
                overdue: m.reached_at.is_none() && m.due_date.is_some_and(|d| d < now),
                counts: Measured::computed(count_tasks(&own, now), own.len() as u64, "tasks"),
                completion: match completion(&own) {
                    Some(c) => Measured::computed(c, own.len() as u64, "tasks"),
                    None if own.is_empty() => Measured::unknown_with(
                        "no task is attached to this milestone",
                        Coverage::none("tasks"),
                    ),
                    None => Measured::unknown_with(
                        "every task of the milestone is cancelled",
                        Coverage::new(0, own.len() as u64, "tasks"),
                    ),
                },
                id: m.id,
                name: m.name,
                phase: m.phase,
                due_date: m.due_date,
                reached_at: m.reached_at,
                first_reached_at: m.first_reached_at,
            }
        })
        .collect()
}

/// Completions per week: the last [`THROUGHPUT_WEEKS`] complete weeks that
/// started on or after the project's creation, plus the running week.
fn throughput(
    tasks: &[TaskRow],
    project_created: DateTime<Utc>,
    now: DateTime<Utc>,
    offset: UtcOffset,
) -> AnalyticsResult<Vec<ThroughputPoint>> {
    let this_week = Bucket::Week.floor(now, offset);
    let earliest = this_week - Duration::weeks(THROUGHPUT_WEEKS as i64);
    let first = Bucket::Week.floor(project_created, offset).max(earliest);
    let range = TimeRange {
        start: first,
        end: Bucket::Week.next(this_week, offset),
        offset,
        open_start: false,
    };
    Ok(Bucket::Week
        .series(&range, None)?
        .into_iter()
        .map(|week| {
            let completed = tasks
                .iter()
                .filter(|t| {
                    t.completed_at
                        .is_some_and(|c| c >= week.start && c < week.end)
                })
                .count() as u64;
            ThroughputPoint {
                partial: week.end > now,
                week,
                completed,
            }
        })
        .collect())
}

pub(crate) async fn project_report(
    pool: &SqlitePool,
    project: ProjectId,
    now: DateTime<Utc>,
    offset: UtcOffset,
) -> AnalyticsResult<ProjectReport> {
    let p = load_project(pool, project).await?;
    let tasks = load_tasks(pool, &p.id).await?;
    let costs = task_costs(pool, &p.id).await?;
    let dependencies = load_dependencies(pool, &p.id).await?;
    let milestones = load_milestones(pool, &p.id).await?;
    let (last_change, _) = history_facts(pool, &p.id).await?;
    let progress: Vec<ProgressTask> = tasks.iter().map(|t| t.progress.clone()).collect();
    let risk = risk::assess(&risk_input(
        &p,
        &tasks,
        &costs,
        dependencies,
        &milestones,
        last_change,
        now,
    ));

    let all_time = Range::from(RangePreset::AllTime).resolve(now, offset)?;
    let filter = Filter {
        project: Some(project),
        ..Filter::default()
    };
    let usage_to_date = usage::totals(pool, &filter, &all_time).await?.figures();
    let without_usage = tasks
        .iter()
        .filter(|t| !costs.contains_key(&t.progress.id))
        .count() as u64;

    let weeks = throughput(&tasks, p.created_at, now, offset)?;
    let complete_weeks: Vec<u64> = weeks
        .iter()
        .filter(|w| !w.partial)
        .map(|w| w.completed)
        .collect();
    let counts = count_tasks(&progress, now);
    let forecast = if counts.total == 0 {
        Projection::withheld(
            "weeks",
            crate::projection::FORECAST_METHOD,
            0,
            "not enough data: the project has no tasks",
        )
    } else if counts.remaining == 0 {
        Projection::withheld(
            "weeks",
            crate::projection::FORECAST_METHOD,
            complete_weeks.len() as u64,
            "nothing to forecast: no task is unfinished",
        )
    } else {
        forecast_weeks_remaining(&complete_weeks, counts.remaining)
    };
    Ok(ProjectReport {
        project_id: p.id,
        company_id: p.company_id,
        name: p.name,
        status: p.status,
        created_at: p.created_at,
        counts: Measured::computed(counts, progress.len() as u64, "tasks"),
        completion: measured_completion(&progress),
        milestones: milestone_statuses(milestones, &tasks, now),
        usage_to_date,
        tasks_without_usage: Measured::computed(without_usage, tasks.len() as u64, "tasks"),
        risk,
        throughput: weeks,
        forecast,
    })
}

/// When a task was created, completed and cancelled.
type Placed = (DateTime<Utc>, Option<DateTime<Utc>>, Option<DateTime<Utc>>);

/// Burn-up / burn-down of a project over a range, from `tasks.created_at`,
/// `tasks.completed_at` and the recorded cancellation time.
pub(crate) async fn burn_chart(
    pool: &SqlitePool,
    project: ProjectId,
    range: &TimeRange,
    bucket: Bucket,
    now: DateTime<Utc>,
) -> AnalyticsResult<BurnChart> {
    let p = load_project(pool, project).await?;
    let tasks = load_tasks(pool, &p.id).await?;
    let (_, cancelled_at) = history_facts(pool, &p.id).await?;
    // (created, completed, cancelled) per task that can be placed in time.
    let mut placed: Vec<Placed> = Vec::new();
    let mut cancelled_without_time = 0u64;
    for t in &tasks {
        let cancelled = if t.progress.status == "cancelled" {
            match cancelled_at
                .get(&t.progress.id)
                .copied()
                .or(t.status_changed_at)
            {
                Some(at) => Some(at),
                None => {
                    cancelled_without_time += 1;
                    continue;
                }
            }
        } else {
            None
        };
        placed.push((t.created_at, t.completed_at, cancelled));
    }
    let first = placed.iter().map(|p| p.0).min();
    let points = bucket
        .series(range, first)?
        .into_iter()
        .filter(|b| b.start <= now)
        .map(|b| {
            let as_of = b.end.min(now);
            let partial = b.end > now;
            // A point in time `as_of` sees everything strictly before the
            // bucket end, or up to and including now for the running bucket.
            let seen = |t: DateTime<Utc>| if partial { t <= as_of } else { t < as_of };
            let scope = placed
                .iter()
                .filter(|(created, _, cancelled)| seen(*created) && !cancelled.is_some_and(seen))
                .count() as u64;
            let completed = placed
                .iter()
                .filter(|(_, done, _)| done.is_some_and(seen))
                .count() as u64;
            BurnPoint {
                bucket: b,
                partial,
                scope,
                completed,
                remaining: scope.saturating_sub(completed),
            }
        })
        .collect();
    Ok(BurnChart {
        points,
        unit: "tasks".to_string(),
        cancelled_without_time,
        basis: Measured::computed_with(
            placed.len() as u64,
            Coverage::new(placed.len() as u64, tasks.len() as u64, "tasks"),
        ),
    })
}

/// One row per project of a company, newest first.
pub(crate) async fn project_summaries(
    pool: &SqlitePool,
    company: aai_core::id::CompanyId,
    page: Page,
    now: DateTime<Utc>,
    offset: UtcOffset,
) -> AnalyticsResult<Paged<ProjectSummary>> {
    let mut count = Sql::new("SELECT COUNT(*) AS n FROM projects WHERE company_id = ?");
    count.bind(company.to_string());
    let total = get_u64(&count.fetch_one(pool).await?, "n")?;
    let mut sql = Sql::new("SELECT id FROM projects WHERE company_id = ?");
    sql.bind(company.to_string());
    sql.push("ORDER BY created_at DESC, id LIMIT ? OFFSET ?");
    sql.bind_int(page.limit_i64()).bind_int(page.offset_i64());
    let mut items = Vec::new();
    for r in &sql.fetch_all(pool).await? {
        let id = get_string(r, "id")?;
        let project: ProjectId = id
            .parse()
            .map_err(|_| AnalyticsError::corrupt("projects", format!("id {id:?}")))?;
        let report = project_report(pool, project, now, offset).await?;
        items.push(ProjectSummary {
            project_id: report.project_id,
            name: report.name,
            status: report.status,
            counts: report.counts,
            completion: report.completion,
            cost_to_date_usd: report.usage_to_date.cost_usd,
            risk_status: report.risk.status,
            findings: report.risk.findings.len() as u64,
            top_finding: report.risk.findings.first().map(|f| f.message.clone()),
        });
    }
    Ok(Paged { items, total, page })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(id: &str, parent: Option<&str>, status: &str, effort: Option<f64>) -> ProgressTask {
        ProgressTask {
            id: id.into(),
            parent: parent.map(str::to_string),
            status: status.into(),
            effort,
            deadline: None,
        }
    }

    #[test]
    fn no_tasks_means_no_percentage() {
        assert_eq!(completion(&[]), None);
        assert_eq!(completion(&[t("a", None, "cancelled", None)]), None);
        assert_eq!(measured_completion(&[]).value, None);
        assert!(
            measured_completion(&[t("a", None, "cancelled", None)])
                .unknown_reason()
                .is_some_and(|r| r.contains("cancelled"))
        );
    }

    #[test]
    fn task_count_basis_when_any_estimate_is_missing() {
        let c = completion(&[
            t("a", None, "completed", Some(8.0)),
            t("b", None, "in_progress", None),
            t("c", None, "cancelled", Some(100.0)),
            t("d", None, "failed", Some(1.0)),
        ])
        .unwrap();
        assert_eq!(c.basis, ProgressBasis::TaskCount);
        assert_eq!((c.done, c.total), (1.0, 3.0));
    }

    #[test]
    fn effort_basis_and_parents_represented_by_live_children() {
        let c = completion(&[
            t("p", None, "in_progress", Some(50.0)), // represented by its children
            t("c1", Some("p"), "completed", Some(3.0)),
            t("c2", Some("p"), "ready", Some(1.0)),
            t("q", None, "completed", Some(4.0)), // its only child is cancelled: counts itself
            t("c3", Some("q"), "cancelled", Some(9.0)),
        ])
        .unwrap();
        assert_eq!(c.basis, ProgressBasis::Effort);
        assert_eq!((c.done, c.total), (7.0, 8.0));
        assert_eq!(c.percent, 87.5);
    }

    #[test]
    fn counts_mirror_the_task_crate() {
        let now = DateTime::<Utc>::UNIX_EPOCH + Duration::days(20_000);
        let mut late = t("a", None, "failed", None);
        late.deadline = Some(now - Duration::days(1));
        let mut done_late = t("b", None, "completed", None);
        done_late.deadline = Some(now - Duration::days(1));
        let c = count_tasks(
            &[
                late,
                done_late,
                t("c", None, "reviewing", None),
                t("d", None, "cancelled", None),
                t("e", None, "blocked", None),
            ],
            now,
        );
        assert_eq!(
            (c.total, c.completed, c.cancelled, c.failed, c.blocked),
            (5, 1, 1, 1, 1)
        );
        assert_eq!((c.remaining, c.in_flight, c.overdue), (3, 1, 1));
    }
}
