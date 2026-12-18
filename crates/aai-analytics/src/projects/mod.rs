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

mod load;
mod reports;

pub(crate) use reports::{burn_chart, project_report, project_summaries};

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
