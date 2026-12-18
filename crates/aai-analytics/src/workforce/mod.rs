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

struct TaskFact {
    id: String,
    assignee: Option<String>,
    department: Option<String>,
    status: String,
    created_at: DateTime<Utc>,
    started_at: Option<DateTime<Utc>>,
    completed_at: Option<DateTime<Utc>>,
    deadline: Option<DateTime<Utc>>,
    /// Estimated effort; only read for unfinished tasks (the only ones whose
    /// effort counts), so finished tasks skip the JSON parse.
    effort: Option<f64>,
    /// Status-history rows recorded for the task before the range end.
    history_rows: u64,
}

async fn load_tasks(
    pool: &SqlitePool,
    filter: &Filter,
    end: DateTime<Utc>,
) -> AnalyticsResult<Vec<TaskFact>> {
    let mut sql = Sql::new(
        "SELECT t.id, t.assignee_id, COALESCE(e.department_id, t.department_id) AS department_id,
                t.status, t.created_at, t.started_at, t.completed_at, t.deadline,
                CASE WHEN t.status NOT IN ('completed', 'cancelled') THEN
                    CAST(CASE WHEN json_valid(t.spec) THEN json_extract(t.spec, '$.estimated_effort') END AS REAL)
                END AS effort,
                (SELECT COUNT(*) FROM task_status_history h WHERE h.task_id = t.id AND h.at < ?) AS history_rows
         FROM tasks t LEFT JOIN employees e ON e.id = t.assignee_id WHERE 1 = 1",
    );
    sql.bind(aai_storage::ts(end));
    if let Some(c) = filter.company {
        sql.push_bind("AND t.company_id = ?", c.to_string());
    }
    if let Some(d) = filter.department {
        sql.push_bind(
            "AND COALESCE(e.department_id, t.department_id) = ?",
            d.to_string(),
        );
    }
    if let Some(p) = filter.project {
        sql.push_bind("AND t.project_id = ?", p.to_string());
    }
    if let Some(e) = filter.employee {
        sql.push_bind("AND t.assignee_id = ?", e.to_string());
    }
    if let Some(k) = &filter.task_kind {
        sql.push_bind(
            "AND CASE WHEN json_valid(t.spec) THEN json_extract(t.spec, '$.kind') END = ?",
            k.clone(),
        );
    }
    let rows = sql.fetch_all(pool).await?;
    rows.iter()
        .map(|r| {
            Ok(TaskFact {
                id: get_string(r, "id")?,
                assignee: get_opt_string(r, "assignee_id")?,
                department: get_opt_string(r, "department_id")?,
                status: get_string(r, "status")?,
                created_at: get_ts(r, "created_at", "tasks")?,
                started_at: get_opt_ts(r, "started_at", "tasks")?,
                completed_at: get_opt_ts(r, "completed_at", "tasks")?,
                deadline: get_opt_ts(r, "deadline", "tasks")?,
                effort: get_opt_f64(r, "effort")?,
                history_rows: get_u64(r, "history_rows")?,
            })
        })
        .collect()
}

/// Status history before the range end, per task, in `seq` order, for the
/// tasks whose facts depend on it (see [`fold_history`]): tasks completed in
/// the range (`completed`, for review and completeness), tasks with a status
/// change inside the range (failures, reworks, blocks), and tasks whose latest
/// change before the end is to `blocked` (blocked time running into the
/// range). For every other task the history contributes nothing but its row
/// count, which [`load_tasks`] counts in SQL, so its rows are not read.
pub(crate) async fn load_history(
    pool: &SqlitePool,
    filter: &Filter,
    range: &TimeRange,
    completed: &[&str],
) -> AnalyticsResult<HashMap<String, Vec<Transition>>> {
    let mut sql =
        Sql::new("SELECT h.task_id, h.from_status, h.to_status, h.at FROM task_status_history h");
    sql.push_bind("WHERE h.at < ?", range.end_text());
    sql.push_bind(
        "AND h.task_id IN (SELECT value FROM json_each(?)",
        serde_json::to_string(completed)?,
    );
    sql.push_bind(
        "UNION SELECT hr.task_id FROM task_status_history hr WHERE hr.at >= ?",
        range.start_text(),
    );
    sql.push_bind("AND hr.at < ?", range.end_text());
    if let Some(c) = filter.company {
        sql.push_bind("AND hr.company_id = ?", c.to_string());
    }
    sql.push_bind(
        "UNION SELECT hb.task_id FROM task_status_history hb WHERE hb.to_status = 'blocked' AND hb.at < ?",
        range.end_text(),
    );
    if let Some(c) = filter.company {
        sql.push_bind("AND hb.company_id = ?", c.to_string());
    }
    sql.push_bind(
        "AND NOT EXISTS (SELECT 1 FROM task_status_history hn
                         WHERE hn.task_id = hb.task_id AND hn.seq > hb.seq AND hn.at < ?))",
        range.end_text(),
    );
    sql.push("ORDER BY h.seq");
    let rows = sql.fetch_all(pool).await?;
    let mut out: HashMap<String, Vec<Transition>> = HashMap::new();
    for r in &rows {
        out.entry(get_string(r, "task_id")?)
            .or_default()
            .push(Transition {
                from: get_opt_string(r, "from_status")?,
                to: get_string(r, "to_status")?,
                at: get_ts(r, "at", "task_status_history")?,
            });
    }
    Ok(out)
}

fn is_terminal(status: &str) -> bool {
    matches!(status, "completed" | "cancelled")
}

fn add_workload(w: &mut Workload, t: &TaskFact, now: DateTime<Utc>) {
    match t.status.as_str() {
        "assigned" => w.assigned += 1,
        "in_progress" => w.in_progress += 1,
        "reviewing" => w.reviewing += 1,
        "testing" => w.testing += 1,
        "waiting" => w.waiting += 1,
        "blocked" => w.blocked += 1,
        "paused" => w.paused += 1,
        "completed" => w.completed += 1,
        "failed" => w.failed += 1,
        _ => {}
    }
    if matches!(
        t.status.as_str(),
        "assigned" | "in_progress" | "reviewing" | "testing"
    ) {
        w.active += 1;
    }
    if !is_terminal(&t.status) {
        if t.deadline.is_some_and(|d| d < now) {
            w.overdue += 1;
        }
        match t.effort {
            Some(e) => w.remaining_effort += e,
            None => w.unestimated_open += 1,
        }
    }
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

/// Tasks and their status history. Returns the tasks completed in the range
/// with the group each belongs to.
async fn fold_tasks(
    pool: &SqlitePool,
    filter: &Filter,
    range: &TimeRange,
    now: DateTime<Utc>,
    grouper: &Grouper<'_>,
    acc: &mut AccMap,
) -> AnalyticsResult<HashMap<String, Option<String>>> {
    let tasks = load_tasks(pool, filter, range.end).await?;
    let completed_in_range: Vec<&str> = tasks
        .iter()
        .filter(|t| t.completed_at.is_some_and(|d| range.contains(d)))
        .map(|t| t.id.as_str())
        .collect();
    let history = load_history(pool, filter, range, &completed_in_range).await?;
    let mut completed_ids: HashMap<String, Option<String>> = HashMap::new();
    for t in &tasks {
        let key = grouper.for_task(t);
        let a = acc.entry(key.clone()).or_default();
        a.tasks_seen += 1;
        add_workload(&mut a.workload, t, now);
        match t.status.as_str() {
            "reviewing" | "testing" => a.in_review_now += 1,
            "failed" => a.failed_now += 1,
            _ => {}
        }
        let rows = history.get(&t.id).map_or(&[][..], Vec::as_slice);
        let facts: TaskHistoryFacts = fold_history(rows, range, now);
        a.history_rows += t.history_rows;
        a.failures += facts.failures_in_range;
        a.reworks += facts.reworks_in_range;
        a.blocks += facts.blocks_in_range;
        a.blocked_seconds += facts.blocked_seconds;
        if let Some(done) = t.completed_at.filter(|d| range.contains(*d)) {
            a.completed += 1;
            a.lead.push(seconds_between(t.created_at, done).max(0.0));
            if let Some(started) = t.started_at {
                a.cycle.push(seconds_between(started, done).max(0.0));
            }
            if !facts.complete {
                a.completed_incomplete_history += 1;
            }
            if let Some(first_time) = facts.accepted_first_time() {
                a.reviewed += 1;
                a.first_time += u64::from(first_time);
            }
            completed_ids.insert(t.id.clone(), key);
        }
    }
    Ok(completed_ids)
}

/// Model cost of the tasks completed in the range.
async fn fold_task_costs(
    pool: &SqlitePool,
    filter: &Filter,
    range: &TimeRange,
    completed: &HashMap<String, Option<String>>,
    acc: &mut AccMap,
) -> AnalyticsResult<()> {
    let mut sql = Sql::new(
        "SELECT u.task_id, TOTAL(u.cost_usd) AS cost, SUM(u.cost_usd IS NOT NULL) AS known,
                SUM(u.success = 1 AND u.cost_usd IS NULL) AS missing
         FROM model_usage u JOIN tasks t ON t.id = u.task_id",
    );
    sql.push_bind("WHERE t.completed_at >= ?", range.start_text());
    sql.push_bind("AND t.completed_at < ?", range.end_text());
    if let Some(c) = filter.company {
        sql.push_bind("AND t.company_id = ?", c.to_string());
    }
    sql.push("GROUP BY u.task_id");
    for r in &sql.fetch_all(pool).await? {
        let task = get_string(r, "task_id")?;
        let Some(key) = completed.get(&task) else {
            continue;
        };
        let a = acc.entry(key.clone()).or_default();
        let known = get_u64(r, "known")?;
        let missing = get_u64(r, "missing")?;
        a.cost_tasks_with_usage += 1;
        a.cost_known_requests += known;
        a.cost_sum += get_opt_f64(r, "cost")?.unwrap_or(0.0);
        if missing > 0 {
            a.cost_any_missing = true;
        } else if known > 0 {
            a.cost_tasks_full += 1;
        }
    }
    Ok(())
}

/// Agent runs overlapping the range and the time they spent in each status.
async fn fold_runs(
    pool: &SqlitePool,
    filter: &Filter,
    range: &TimeRange,
    now: DateTime<Utc>,
    grouper: &Grouper<'_>,
    acc: &mut AccMap,
) -> AnalyticsResult<()> {
    let mut sql = Sql::new(
        "SELECT r.id, r.employee_id, r.status, r.created_at, r.finished_at,
                CASE WHEN json_valid(r.state) THEN json_extract(r.state, '$.steps') END AS steps,
                CASE WHEN json_valid(r.state) THEN json_extract(r.state, '$.model_switches') END AS switches
         FROM agent_runs r",
    );
    sql.push_bind("WHERE r.created_at < ?", range.end_text());
    sql.push_bind(
        "AND (r.finished_at IS NULL OR r.finished_at >= ?)",
        range.start_text(),
    );
    if let Some(c) = filter.company {
        sql.push_bind("AND r.company_id = ?", c.to_string());
    }
    if let Some(e) = filter.employee {
        sql.push_bind("AND r.employee_id = ?", e.to_string());
    }
    let mut run_ends: HashMap<String, RunEnd> = HashMap::new();
    let mut earliest_run: Option<DateTime<Utc>> = None;
    for r in &sql.fetch_all(pool).await? {
        let employee = get_string(r, "employee_id")?;
        let created = get_ts(r, "created_at", "agent_runs")?;
        let finished = get_opt_ts(r, "finished_at", "agent_runs")?;
        let Some(key) = grouper.for_employee(Some(&employee)) else {
            continue;
        };
        run_ends.insert(
            get_string(r, "id")?,
            RunEnd {
                finished_at: finished,
            },
        );
        earliest_run = Some(earliest_run.map_or(created, |e| e.min(created)));
        let a = acc.entry(key).or_default();
        a.agent_records += 1;
        if range.contains(created) {
            a.agent.runs_started += 1;
            a.agent.steps += get_u64(r, "steps")?;
            a.agent.model_switches += get_u64(r, "switches")?;
        }
        if finished.is_some_and(|f| range.contains(f)) {
            match get_string(r, "status")?.as_str() {
                "completed" => a.agent.runs_completed += 1,
                "failed" => a.agent.runs_failed += 1,
                _ => {}
            }
        }
    }
    let Some(from) = earliest_run else {
        return Ok(());
    };
    let evs = events::fetch(
        pool,
        &["agent_status_changed"],
        Window::Between(from, range.end),
    )
    .await?;
    let status_events: Vec<StatusEvent> = evs
        .iter()
        .filter_map(|e| {
            let run = e.text("/run_id")?;
            run_ends.contains_key(run).then(|| StatusEvent {
                run_id: run.to_string(),
                employee_id: e.text("/employee_id").unwrap_or_default().to_string(),
                at: e.at,
                status: e.text("/status").unwrap_or("unknown").to_string(),
            })
        })
        .collect();
    for e in &status_events {
        if let Some(key) = grouper.for_employee(Some(&e.employee_id)) {
            acc.entry(key).or_default().status_events += 1;
        }
    }
    for (employee, by_status) in agent::status_seconds(&status_events, &run_ends, range, now) {
        if let Some(key) = grouper.for_employee(Some(&employee)) {
            let a = acc.entry(key).or_default();
            for (status, secs) in by_status {
                *a.status_seconds.entry(status).or_default() += secs;
            }
        }
    }
    Ok(())
}

/// Tool invocations (`tool_audit`) and runtime execution records (`tool_executions`).
async fn fold_tools(
    pool: &SqlitePool,
    filter: &Filter,
    range: &TimeRange,
    grouper: &Grouper<'_>,
    acc: &mut AccMap,
) -> AnalyticsResult<()> {
    let mut sql = Sql::new(
        "SELECT a.employee_id, a.outcome, COUNT(*) AS n, TOTAL(a.duration_ms) AS ms FROM tool_audit a",
    );
    sql.push_bind("WHERE a.at >= ?", range.start_text());
    sql.push_bind("AND a.at < ?", range.end_text());
    if let Some(e) = filter.employee {
        sql.push_bind("AND a.employee_id = ?", e.to_string());
    }
    sql.push("GROUP BY a.employee_id, a.outcome");
    for r in &sql.fetch_all(pool).await? {
        let employee = get_string(r, "employee_id")?;
        if let Some(key) = grouper.for_employee(Some(&employee)) {
            let a = acc.entry(key).or_default();
            let n = get_u64(r, "n")?;
            a.agent_records += n;
            *a.agent
                .tool_calls_by_outcome
                .entry(get_string(r, "outcome")?)
                .or_default() += n;
            a.agent.tool_duration_ms += get_opt_f64(r, "ms")?.unwrap_or(0.0).max(0.0) as u64;
        }
    }
    let mut sql = Sql::new(
        "SELECT r.employee_id, x.status, COUNT(*) AS n
         FROM tool_executions x JOIN agent_runs r ON r.id = x.run_id",
    );
    sql.push_bind("WHERE x.started_at >= ?", range.start_text());
    sql.push_bind("AND x.started_at < ?", range.end_text());
    if let Some(e) = filter.employee {
        sql.push_bind("AND r.employee_id = ?", e.to_string());
    }
    sql.push("GROUP BY r.employee_id, x.status");
    for r in &sql.fetch_all(pool).await? {
        let employee = get_string(r, "employee_id")?;
        if let Some(key) = grouper.for_employee(Some(&employee)) {
            let a = acc.entry(key).or_default();
            let n = get_u64(r, "n")?;
            a.agent_records += n;
            *a.agent
                .tool_executions_by_status
                .entry(get_string(r, "status")?)
                .or_default() += n;
        }
    }
    Ok(())
}

async fn fold_handovers(
    pool: &SqlitePool,
    filter: &Filter,
    range: &TimeRange,
    grouper: &Grouper<'_>,
    acc: &mut AccMap,
) -> AnalyticsResult<()> {
    let mut sql = Sql::new(
        "SELECT h.employee_id,
                CASE WHEN json_valid(h.report) THEN json_extract(h.report, '$.reason.type') END AS reason,
                COUNT(*) AS n
         FROM handovers h",
    );
    sql.push_bind("WHERE h.at >= ?", range.start_text());
    sql.push_bind("AND h.at < ?", range.end_text());
    if let Some(e) = filter.employee {
        sql.push_bind("AND h.employee_id = ?", e.to_string());
    }
    sql.push("GROUP BY h.employee_id, reason");
    for r in &sql.fetch_all(pool).await? {
        let employee = get_string(r, "employee_id")?;
        if let Some(key) = grouper.for_employee(Some(&employee)) {
            let a = acc.entry(key).or_default();
            let n = get_u64(r, "n")?;
            a.agent_records += n;
            let reason = get_opt_string(r, "reason")?.unwrap_or_else(|| "unrecorded".to_string());
            *a.agent.handovers_written.entry(reason).or_default() += n;
        }
    }
    Ok(())
}

/// Blockers raised and task reassignments, from the event log.
async fn fold_events(
    pool: &SqlitePool,
    range: &TimeRange,
    grouper: &Grouper<'_>,
    acc: &mut AccMap,
) -> AnalyticsResult<()> {
    let evs = events::fetch(
        pool,
        &["agent_blocked", "task_assigned"],
        Window::In(*range),
    )
    .await?;
    for e in &evs {
        if e.kind == "agent_blocked" {
            if let Some(key) = grouper.for_employee(e.text("/employee_id")) {
                acc.entry(key).or_default().blockers_raised += 1;
            }
            continue;
        }
        let Some(previous) = e.text("/previous_assignee_id") else {
            continue;
        };
        let to = e.text("/assignee_id");
        if to == Some(previous) {
            continue;
        }
        if let Some(key) = grouper.for_employee(Some(previous)) {
            let a = acc.entry(key).or_default();
            a.agent.tasks_reassigned_out += 1;
            a.agent_records += 1;
        }
        if let Some(to) = to
            && let Some(key) = grouper.for_employee(Some(to))
        {
            let a = acc.entry(key).or_default();
            a.agent.tasks_reassigned_in += 1;
            a.agent_records += 1;
        }
    }
    Ok(())
}

fn distribution(samples: Vec<f64>, of: u64, what: &str) -> Measured<Distribution> {
    let coverage = Coverage::new(samples.len() as u64, of, "completed tasks");
    match Distribution::from_samples(samples) {
        Some(d) => Measured::computed_with(d, coverage),
        None if of == 0 => {
            Measured::unknown_with("no tasks were completed in this selection", coverage)
        }
        None => Measured::unknown_with(
            format!("{what} was not recorded for any of the {of} completed task(s)"),
            coverage,
        ),
    }
}

const HISTORY_NOTE: &str =
    "from task_status_history; tasks created before status history existed have no rows";

fn finalize(key: GroupKey, a: Acc) -> WorkforceRow {
    let history_cov =
        || Coverage::complete(a.history_rows, "status changes").with_note(HISTORY_NOTE);
    let tasks = TaskOutcomes {
        completed: Measured::count(a.completed, "tasks"),
        failures: Measured::computed_with(a.failures, history_cov()),
        in_review_now: Measured::computed(a.in_review_now, a.tasks_seen, "tasks"),
        failed_now: Measured::computed(a.failed_now, a.tasks_seen, "tasks"),
        cycle_time_seconds: distribution(a.cycle, a.completed, "the start time (tasks.started_at)"),
        lead_time_seconds: distribution(a.lead, a.completed, "the completion time"),
    };
    let review_cov = {
        let c = Coverage::new(a.reviewed, a.completed, "completed tasks");
        if a.completed_incomplete_history > 0 {
            c.with_note(format!(
                "{} completed task(s) have an incomplete status history",
                a.completed_incomplete_history
            ))
        } else {
            c
        }
    };
    let first_time_acceptance_rate = if a.reviewed == 0 {
        Measured::unknown_with(
            "no task completed in this selection went through reviewing or testing",
            review_cov,
        )
    } else {
        Measured::computed_with(a.first_time as f64 / a.reviewed as f64, review_cov)
    };
    let review = ReviewFigures {
        first_time_acceptance_rate,
        rework_transitions: Measured::computed_with(a.reworks, history_cov()),
    };
    let blocked_task_seconds = if a.history_rows == 0 {
        Measured::unknown_with(
            "no status history is recorded for the tasks in this selection",
            Coverage::none("status changes"),
        )
    } else {
        Measured::computed_with(a.blocked_seconds, history_cov())
    };
    let blockers = BlockerFigures {
        tasks_blocked: Measured::computed_with(a.blocks, history_cov()),
        blockers_raised: Measured::computed_with(
            a.blockers_raised,
            Coverage::complete(a.blockers_raised, "recorded events").with_note(EVENT_LOG_NOTE),
        ),
        blocked_task_seconds,
    };
    let agent_status_seconds = if a.status_events == 0 {
        Measured::unknown_with(
            "no agent status change was recorded for runs overlapping this range",
            Coverage::none("recorded events"),
        )
    } else {
        Measured::computed_with(
            a.status_seconds,
            Coverage::complete(a.status_events, "recorded events").with_note(
                "time before a run's first recorded status is not attributed, and application \
                 downtime is not recorded, so it counts towards the status a run was left in",
            ),
        )
    };
    let cost_cov = Coverage::new(a.cost_tasks_full, a.completed, "completed tasks");
    let cost_per_completed_task = if a.completed == 0 {
        Measured::unknown_with("no tasks were completed in this selection", cost_cov)
    } else if a.cost_tasks_with_usage == 0 {
        Measured::unknown_with(
            "no model usage is recorded against the completed tasks",
            cost_cov,
        )
    } else if a.cost_known_requests == 0 {
        Measured::unknown_with(
            "no request made for the completed tasks has a recorded cost",
            cost_cov,
        )
    } else {
        let mut m = Measured::computed_with(a.cost_sum / a.cost_tasks_with_usage as f64, cost_cov);
        m.lower_bound = a.cost_any_missing;
        m
    };
    WorkforceRow {
        key,
        employees: a.employees,
        tasks,
        review,
        blockers,
        agent: Measured::computed(a.agent, a.agent_records, "runtime records"),
        agent_status_seconds,
        cost_per_completed_task,
        workload_now: Measured::computed(a.workload, a.tasks_seen, "tasks"),
    }
}
