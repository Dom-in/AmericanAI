//! Workforce figures per employee, department or company.
//!
//! There is deliberately no composite "productivity score": the components
//! are reported side by side, each with its basis.
//!
//! Attribution rules:
//! * a task belongs to its **current** assignee (`tasks.assignee_id`); the
//!   schema does not record who owned a task at the time of a past status
//!   change, so a reassigned task counts for its latest owner;
//! * in department grouping a task follows its assignee's department, or its
//!   own `department_id` when unassigned;
//! * runs, tool calls, handovers and agent events carry their employee id.

pub mod agent;
pub mod history;

use crate::error::AnalyticsResult;
use crate::events::{self, EVENT_LOG_NOTE, Window};
use crate::filter::{Dimension, Filter, Page, Paged};
use crate::measured::{Coverage, Measured};
use crate::range::{TimeRange, seconds_between};
use crate::scope::{EmployeeRef, department_names, load_employees};
use crate::sql::{Sql, get_opt_f64, get_opt_string, get_opt_ts, get_string, get_ts, get_u64};
use crate::stats::Distribution;
use agent::{RunEnd, StatusEvent};
use chrono::{DateTime, Utc};
use history::{TaskHistoryFacts, Transition, fold_history};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::collections::{BTreeMap, HashMap};

mod fold;
mod load;
mod rows;
use fold::*;
use load::*;
use rows::*;

pub const WORKFORCE_DIMENSIONS: [Dimension; 5] = [
    Dimension::Company,
    Dimension::Department,
    Dimension::Project,
    Dimension::Employee,
    Dimension::TaskKind,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkforceGroup {
    Employee,
    Department,
    /// One row for everything the filter selects.
    Company,
}

/// Task outcomes of a group.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskOutcomes {
    /// Tasks whose `completed_at` falls in the range.
    pub completed: Measured<u64>,
    /// Transitions to `failed` recorded in the range (one task can fail twice).
    pub failures: Measured<u64>,
    /// Tasks in `reviewing` or `testing` right now.
    pub in_review_now: Measured<u64>,
    /// Tasks in `failed` right now.
    pub failed_now: Measured<u64>,
    /// `started_at -> completed_at`, seconds, over tasks completed in the range.
    pub cycle_time_seconds: Measured<Distribution>,
    /// `created_at -> completed_at`, seconds, over tasks completed in the range.
    pub lead_time_seconds: Measured<Distribution>,
}

/// Review quality, from status history.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReviewFigures {
    /// Formula: of the tasks completed in the range that entered `reviewing`
    /// or `testing` at least once, the share that was never sent back
    /// (`reviewing|testing -> in_progress`). Coverage counts how many
    /// completed tasks went through review at all.
    pub first_time_acceptance_rate: Measured<f64>,
    /// `reviewing|testing -> in_progress` transitions recorded in the range.
    pub rework_transitions: Measured<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BlockerFigures {
    /// Transitions of the group's tasks to `blocked` in the range.
    pub tasks_blocked: Measured<u64>,
    /// `agent_blocked` events (an agent reported a blocker) in the range.
    pub blockers_raised: Measured<u64>,
    /// Seconds the group's tasks spent in `blocked` inside the range.
    pub blocked_task_seconds: Measured<f64>,
}

/// Counts of the runtime's work for a group, inside the range.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AgentCounts {
    /// Runs created in the range.
    pub runs_started: u64,
    /// Runs that finished in the range with status `completed` / `failed`.
    pub runs_completed: u64,
    pub runs_failed: u64,
    /// Steps and model switches of the runs created in the range (run counters
    /// are cumulative per run and not time-stamped per step).
    pub steps: u64,
    pub model_switches: u64,
    /// Tool invocation attempts in the range by `tool_audit.outcome`.
    pub tool_calls_by_outcome: BTreeMap<String, u64>,
    pub tool_duration_ms: u64,
    /// Runtime execution records in the range by `tool_executions.status`
    /// (`uncertain` = started, outcome never confirmed).
    pub tool_executions_by_status: BTreeMap<String, u64>,
    /// Handover reports written in the range, by reason type.
    pub handovers_written: BTreeMap<String, u64>,
    /// Tasks that arrived from / left to another employee (`task_assigned`
    /// events with a previous assignee) in the range.
    pub tasks_reassigned_in: u64,
    pub tasks_reassigned_out: u64,
}

/// What the group has on its plate right now. Mirrors
/// `aai_tasks::progress::EmployeeWorkload`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Workload {
    /// assigned + in_progress + reviewing + testing
    pub active: u64,
    pub assigned: u64,
    pub in_progress: u64,
    pub reviewing: u64,
    pub testing: u64,
    pub waiting: u64,
    pub blocked: u64,
    pub paused: u64,
    pub completed: u64,
    pub failed: u64,
    /// Not completed/cancelled and past the deadline.
    pub overdue: u64,
    /// Sum of `spec.estimated_effort` over unfinished tasks that have one.
    pub remaining_effort: f64,
    /// Unfinished tasks without an estimate (not part of `remaining_effort`).
    pub unestimated_open: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct GroupKey {
    pub group: GroupKind,
    /// Employee / department id; `None` for the company row and for the
    /// "unassigned" / "no department" rows.
    pub id: Option<String>,
    pub name: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupKind {
    Employee,
    Department,
    Company,
    /// Work nobody is assigned to (employee grouping) or that belongs to no
    /// department (department grouping).
    Unassigned,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkforceRow {
    pub key: GroupKey,
    /// Stored employees in the group, whatever their status.
    pub employees: u64,
    pub tasks: TaskOutcomes,
    pub review: ReviewFigures,
    pub blockers: BlockerFigures,
    pub agent: Measured<AgentCounts>,
    /// Seconds per agent status inside the range, from `agent_status_changed`
    /// events (see [`agent::status_seconds`] for the rules and their limits).
    pub agent_status_seconds: Measured<BTreeMap<String, f64>>,
    /// Formula: known model cost of the tasks completed in the range (all of
    /// their requests, whenever made) / number of those tasks that have at
    /// least one usage record. Coverage counts the completed tasks whose cost
    /// is fully known; a lower bound when any request lacks a cost.
    pub cost_per_completed_task: Measured<f64>,
    pub workload_now: Measured<Workload>,
}

#[derive(Debug, Default)]
struct Acc {
    employees: u64,
    tasks_seen: u64,
    completed: u64,
    cycle: Vec<f64>,
    lead: Vec<f64>,
    failures: u64,
    in_review_now: u64,
    failed_now: u64,
    reviewed: u64,
    first_time: u64,
    reworks: u64,
    history_rows: u64,
    completed_incomplete_history: u64,
    blocks: u64,
    blocked_seconds: f64,
    blockers_raised: u64,
    agent: AgentCounts,
    agent_records: u64,
    status_seconds: BTreeMap<String, f64>,
    status_events: u64,
    cost_sum: f64,
    cost_known_requests: u64,
    cost_tasks_with_usage: u64,
    cost_tasks_full: u64,
    cost_any_missing: bool,
    workload: Workload,
}

/// Decides which group an employee-attributed or task-attributed fact lands in.
struct Grouper<'a> {
    group: WorkforceGroup,
    employees: &'a HashMap<String, EmployeeRef>,
    /// The filter restricts who is in scope: facts of other employees are dropped.
    restricted: bool,
}

impl Grouper<'_> {
    /// Group id for a fact attributed to an employee. `None` = drop the fact.
    fn for_employee(&self, employee: Option<&str>) -> Option<Option<String>> {
        let known = employee.and_then(|e| self.employees.get(e));
        if self.restricted && known.is_none() {
            return None;
        }
        Some(match self.group {
            WorkforceGroup::Company => None,
            WorkforceGroup::Employee => employee.map(str::to_string),
            WorkforceGroup::Department => known.and_then(|e| e.department_id.clone()),
        })
    }

    fn for_task(&self, t: &TaskFact) -> Option<String> {
        match self.group {
            WorkforceGroup::Company => None,
            WorkforceGroup::Employee => t.assignee.clone(),
            WorkforceGroup::Department => t.department.clone(),
        }
    }
}

type AccMap = BTreeMap<Option<String>, Acc>;

pub(crate) async fn workforce(
    pool: &SqlitePool,
    filter: &Filter,
    range: &TimeRange,
    group: WorkforceGroup,
    page: Page,
    now: DateTime<Utc>,
) -> AnalyticsResult<Paged<WorkforceRow>> {
    let employees = load_employees(pool, filter).await?;
    let departments = department_names(pool, filter).await?;
    let restricted =
        filter.company.is_some() || filter.department.is_some() || filter.employee.is_some();
    let grouper = Grouper {
        group,
        employees: &employees,
        restricted,
    };
    let mut acc: AccMap = BTreeMap::new();

    // Every employee / department in scope gets a row, active or not.
    match group {
        WorkforceGroup::Company => {
            acc.entry(None).or_default().employees = employees.len() as u64;
        }
        WorkforceGroup::Employee => {
            for id in employees.keys() {
                acc.entry(Some(id.clone())).or_default().employees = 1;
            }
        }
        WorkforceGroup::Department => {
            for id in departments.keys() {
                if filter.department.is_none_or(|d| d.to_string() == *id) {
                    acc.entry(Some(id.clone())).or_default();
                }
            }
            for e in employees.values() {
                acc.entry(e.department_id.clone()).or_default().employees += 1;
            }
        }
    }

    let completed = fold_tasks(pool, filter, range, now, &grouper, &mut acc).await?;
    fold_task_costs(pool, filter, range, &completed, &mut acc).await?;
    fold_runs(pool, filter, range, now, &grouper, &mut acc).await?;
    fold_tools(pool, filter, range, &grouper, &mut acc).await?;
    fold_handovers(pool, filter, range, &grouper, &mut acc).await?;
    fold_events(pool, range, &grouper, &mut acc).await?;

    let mut rows: Vec<WorkforceRow> = acc
        .into_iter()
        .map(|(id, a)| {
            let key = match (group, &id) {
                (WorkforceGroup::Company, _) => GroupKey {
                    group: GroupKind::Company,
                    id: None,
                    name: None,
                },
                (WorkforceGroup::Employee, Some(e)) => GroupKey {
                    group: GroupKind::Employee,
                    name: employees.get(e).map(|x| x.name.clone()),
                    id,
                },
                (WorkforceGroup::Department, Some(d)) => GroupKey {
                    group: GroupKind::Department,
                    name: departments.get(d).cloned(),
                    id,
                },
                (_, None) => GroupKey {
                    group: GroupKind::Unassigned,
                    id: None,
                    name: None,
                },
            };
            finalize(key, a)
        })
        .collect();
    rows.sort_by(|a, b| {
        a.key
            .group
            .cmp(&b.key.group)
            .then_with(|| a.key.name.cmp(&b.key.name))
            .then_with(|| a.key.id.cmp(&b.key.id))
    });
    let total = rows.len() as u64;
    let items = rows
        .into_iter()
        .skip(page.offset as usize)
        .take(page.limit as usize)
        .collect();
    Ok(Paged { items, total, page })
}
