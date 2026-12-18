//! Rule-based risk detection for a project.
//!
//! Every finding names the rule that produced it and the record that shows
//! the problem. There is no score and no opinion: a rule either matches the
//! stored data or it does not, and each rule is a pure, separately tested
//! function of [`RiskInput`].
//!
//! | Rule | Fires when |
//! |------|------------|
//! | `overdue_task` | an unfinished task's deadline is in the past |
//! | `failed_task` | a task is in status `failed` |
//! | `blocked_task` | a task is in status `blocked` |
//! | `broken_dependency` | an unfinished task depends on a `failed` or `cancelled` task and no override exists |
//! | `milestone_overdue` | a milestone's due date is past and it is not reached |
//! | `stalled` | the project is `active`, has unfinished tasks, and no task changed status for [`STALL_DAYS`] days |
//! | `no_actionable_work` | there are unfinished tasks and every one is `blocked`, `failed`, `paused` or `waiting` |
//! | `over_budget` | a task's known model cost exceeds its `spec.budget_usd` |

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// `stalled` fires after this many days without a recorded status change.
pub const STALL_DAYS: i64 = 7;
/// A task blocked for at least this many days is a high-severity finding.
pub const BLOCKED_LONG_DAYS: i64 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskRule {
    OverdueTask,
    FailedTask,
    BlockedTask,
    BrokenDependency,
    MilestoneOverdue,
    Stalled,
    NoActionableWork,
    OverBudget,
}

impl RiskRule {
    pub const ALL: [RiskRule; 8] = [
        RiskRule::OverdueTask,
        RiskRule::FailedTask,
        RiskRule::BlockedTask,
        RiskRule::BrokenDependency,
        RiskRule::MilestoneOverdue,
        RiskRule::Stalled,
        RiskRule::NoActionableWork,
        RiskRule::OverBudget,
    ];

    pub fn code(self) -> &'static str {
        match self {
            RiskRule::OverdueTask => "overdue_task",
            RiskRule::FailedTask => "failed_task",
            RiskRule::BlockedTask => "blocked_task",
            RiskRule::BrokenDependency => "broken_dependency",
            RiskRule::MilestoneOverdue => "milestone_overdue",
            RiskRule::Stalled => "stalled",
            RiskRule::NoActionableWork => "no_actionable_work",
            RiskRule::OverBudget => "over_budget",
        }
    }

    /// The condition, in words.
    pub fn description(self) -> &'static str {
        match self {
            RiskRule::OverdueTask => "an unfinished task is past its deadline",
            RiskRule::FailedTask => "a task is in status failed",
            RiskRule::BlockedTask => "a task is in status blocked",
            RiskRule::BrokenDependency => {
                "an unfinished task depends on a failed or cancelled task without an override"
            }
            RiskRule::MilestoneOverdue => "a milestone is past its due date and not reached",
            RiskRule::Stalled => {
                "the project is active with unfinished tasks and no task changed status for 7 days"
            }
            RiskRule::NoActionableWork => {
                "every unfinished task is blocked, failed, paused or waiting"
            }
            RiskRule::OverBudget => "a task's known model cost exceeds its budget",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Medium,
    High,
}

/// One concrete problem visible in the data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RiskFinding {
    pub rule: RiskRule,
    pub severity: Severity,
    /// The task that shows it, if the finding is about a task.
    pub task_id: Option<String>,
    pub milestone_id: Option<String>,
    /// The concrete reason, with names and durations from the data.
    pub message: String,
}

/// Overall reading of the findings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskStatus {
    /// The project has no tasks: nothing can be said.
    NoData,
    /// `no_actionable_work` fired.
    Blocked,
    /// At least one rule fired.
    AtRisk,
    /// No rule fired. Not a statement that the project is healthy - only that
    /// none of the documented rules matched.
    NoRuleFired,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RiskAssessment {
    pub status: RiskStatus,
    /// Most severe first.
    pub findings: Vec<RiskFinding>,
    /// Rules that could not be evaluated, with the reason (e.g. `stalled`
    /// without any recorded status change).
    pub not_evaluated: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RiskTask {
    pub id: String,
    pub title: String,
    pub status: String,
    pub assigned: bool,
    /// `tasks.priority`
    pub priority: String,
    pub deadline: Option<DateTime<Utc>>,
    /// `tasks.status_changed_at`
    pub status_since: Option<DateTime<Utc>>,
    /// Message of `tasks.status_reason`.
    pub status_reason: Option<String>,
    /// `spec.budget_usd`
    pub budget_usd: Option<f64>,
    /// Sum of recorded costs of the task's requests; `None` when no request
    /// has a recorded cost.
    pub known_cost_usd: Option<f64>,
}

impl RiskTask {
    pub fn is_open(&self) -> bool {
        !matches!(self.status.as_str(), "completed" | "cancelled")
    }
}

/// An edge "task depends on dependency" without an override.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RiskDependency {
    pub task_id: String,
    pub depends_on_id: String,
    pub depends_on_title: String,
    pub depends_on_status: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RiskMilestone {
    pub id: String,
    pub name: String,
    pub due_date: Option<DateTime<Utc>>,
    pub reached_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RiskInput {
    /// `projects.status`
    pub project_status: String,
    pub tasks: Vec<RiskTask>,
    pub dependencies: Vec<RiskDependency>,
    pub milestones: Vec<RiskMilestone>,
    /// Latest recorded status change of any task of the project.
    pub last_status_change: Option<DateTime<Utc>>,
    pub now: DateTime<Utc>,
}

/// "3 days", "5 hours", "12 minutes".
pub(crate) fn humanize(d: Duration) -> String {
    let unit = |n: i64, name: &str| format!("{n} {name}{}", if n == 1 { "" } else { "s" });
    if d.num_days() >= 1 {
        unit(d.num_days(), "day")
    } else if d.num_hours() >= 1 {
        unit(d.num_hours(), "hour")
    } else {
        unit(d.num_minutes().max(1), "minute")
    }
}

fn task_finding(rule: RiskRule, severity: Severity, t: &RiskTask, message: String) -> RiskFinding {
    RiskFinding {
        rule,
        severity,
        task_id: Some(t.id.clone()),
        milestone_id: None,
        message,
    }
}

pub fn rule_overdue_task(input: &RiskInput) -> Vec<RiskFinding> {
    input
        .tasks
        .iter()
        .filter(|t| t.is_open())
        .filter_map(|t| {
            let deadline = t.deadline.filter(|d| *d < input.now)?;
            let late = humanize(input.now - deadline);
            let urgent = matches!(t.priority.as_str(), "high" | "critical");
            let owner = if t.assigned {
                ""
            } else {
                ", nobody is assigned"
            };
            Some(task_finding(
                RiskRule::OverdueTask,
                if urgent || !t.assigned {
                    Severity::High
                } else {
                    Severity::Medium
                },
                t,
                format!(
                    "\"{}\" is {late} past its deadline (status {}{owner})",
                    t.title, t.status
                ),
            ))
        })
        .collect()
}

pub fn rule_failed_task(input: &RiskInput) -> Vec<RiskFinding> {
    let open: HashMap<&str, bool> = input
        .tasks
        .iter()
        .map(|t| (t.id.as_str(), t.is_open()))
        .collect();
    input
        .tasks
        .iter()
        .filter(|t| t.status == "failed")
        .map(|t| {
            let waiting = input
                .dependencies
                .iter()
                .filter(|d| {
                    d.depends_on_id == t.id
                        && open.get(d.task_id.as_str()).copied().unwrap_or(false)
                })
                .count();
            let why = t
                .status_reason
                .as_ref()
                .map_or_else(String::new, |r| format!(": {r}"));
            let (severity, tail) = if waiting > 0 {
                (
                    Severity::High,
                    format!("; {waiting} unfinished task(s) depend on it"),
                )
            } else {
                (Severity::Medium, String::new())
            };
            task_finding(
                RiskRule::FailedTask,
                severity,
                t,
                format!("\"{}\" failed{why}{tail}", t.title),
            )
        })
        .collect()
}

pub fn rule_blocked_task(input: &RiskInput) -> Vec<RiskFinding> {
    input
        .tasks
        .iter()
        .filter(|t| t.status == "blocked")
        .map(|t| {
            let why = t
                .status_reason
                .as_ref()
                .map_or_else(|| "no reason recorded".to_string(), Clone::clone);
            let (severity, since) = match t.status_since {
                Some(s) if input.now > s => (
                    if input.now - s >= Duration::days(BLOCKED_LONG_DAYS) {
                        Severity::High
                    } else {
                        Severity::Medium
                    },
                    format!(" for {}", humanize(input.now - s)),
                ),
                _ => (Severity::Medium, String::new()),
            };
            task_finding(
                RiskRule::BlockedTask,
                severity,
                t,
                format!("\"{}\" has been blocked{since}: {why}", t.title),
            )
        })
        .collect()
}

pub fn rule_broken_dependency(input: &RiskInput) -> Vec<RiskFinding> {
    let by_id: HashMap<&str, &RiskTask> = input.tasks.iter().map(|t| (t.id.as_str(), t)).collect();
    input
        .dependencies
        .iter()
        .filter(|d| matches!(d.depends_on_status.as_str(), "failed" | "cancelled"))
        .filter_map(|d| {
            let t = by_id.get(d.task_id.as_str()).filter(|t| t.is_open())?;
            Some(task_finding(
                RiskRule::BrokenDependency,
                Severity::High,
                t,
                format!(
                    "\"{}\" ({}) depends on \"{}\", which is {}",
                    t.title, t.status, d.depends_on_title, d.depends_on_status
                ),
            ))
        })
        .collect()
}

pub fn rule_milestone_overdue(input: &RiskInput) -> Vec<RiskFinding> {
    input
        .milestones
        .iter()
        .filter(|m| m.reached_at.is_none())
        .filter_map(|m| {
            let due = m.due_date.filter(|d| *d < input.now)?;
            Some(RiskFinding {
                rule: RiskRule::MilestoneOverdue,
                severity: Severity::High,
                task_id: None,
                milestone_id: Some(m.id.clone()),
                message: format!(
                    "milestone \"{}\" was due {} ago and is not reached",
                    m.name,
                    humanize(input.now - due)
                ),
            })
        })
        .collect()
}

/// `Err` carries the reason the rule could not be evaluated.
pub fn rule_stalled(input: &RiskInput) -> Result<Vec<RiskFinding>, String> {
    let open = input.tasks.iter().filter(|t| t.is_open()).count();
    if input.project_status != "active" || open == 0 {
        return Ok(Vec::new());
    }
    let Some(last) = input.last_status_change else {
        return Err(
            "stalled: no status change is recorded for this project's tasks, so inactivity \
             cannot be measured"
                .to_string(),
        );
    };
    if input.now - last < Duration::days(STALL_DAYS) {
        return Ok(Vec::new());
    }
    Ok(vec![RiskFinding {
        rule: RiskRule::Stalled,
        severity: Severity::Medium,
        task_id: None,
        milestone_id: None,
        message: format!(
            "no task has changed status for {} while {open} task(s) are unfinished",
            humanize(input.now - last)
        ),
    }])
}

pub fn rule_no_actionable_work(input: &RiskInput) -> Vec<RiskFinding> {
    let open: Vec<&RiskTask> = input.tasks.iter().filter(|t| t.is_open()).collect();
    let stuck = |t: &&RiskTask| {
        matches!(
            t.status.as_str(),
            "blocked" | "failed" | "paused" | "waiting"
        )
    };
    if open.is_empty() || !open.iter().all(stuck) {
        return Vec::new();
    }
    let mut counts: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for t in &open {
        *counts.entry(t.status.as_str()).or_default() += 1;
    }
    let detail: Vec<String> = counts.iter().map(|(s, n)| format!("{n} {s}")).collect();
    vec![RiskFinding {
        rule: RiskRule::NoActionableWork,
        severity: Severity::High,
        task_id: None,
        milestone_id: None,
        message: format!(
            "none of the {} unfinished task(s) can be worked on ({})",
            open.len(),
            detail.join(", ")
        ),
    }]
}

pub fn rule_over_budget(input: &RiskInput) -> Vec<RiskFinding> {
    input
        .tasks
        .iter()
        .filter_map(|t| {
            let (budget, cost) = (t.budget_usd?, t.known_cost_usd?);
            (cost > budget).then(|| {
                task_finding(
                    RiskRule::OverBudget,
                    Severity::Medium,
                    t,
                    format!(
                        "\"{}\" has a recorded model cost of at least ${cost:.2} against a budget of ${budget:.2}",
                        t.title
                    ),
                )
            })
        })
        .collect()
}

/// Run every rule.
pub fn assess(input: &RiskInput) -> RiskAssessment {
    if input.tasks.is_empty() && input.milestones.is_empty() {
        return RiskAssessment {
            status: RiskStatus::NoData,
            findings: Vec::new(),
            not_evaluated: vec!["the project has no tasks and no milestones".to_string()],
        };
    }
    let mut findings = Vec::new();
    let mut not_evaluated = Vec::new();
    findings.extend(rule_overdue_task(input));
    findings.extend(rule_failed_task(input));
    findings.extend(rule_blocked_task(input));
    findings.extend(rule_broken_dependency(input));
    findings.extend(rule_milestone_overdue(input));
    match rule_stalled(input) {
        Ok(f) => findings.extend(f),
        Err(why) => not_evaluated.push(why),
    }
    findings.extend(rule_no_actionable_work(input));
    findings.extend(rule_over_budget(input));
    findings.sort_by(|a, b| {
        b.severity
            .cmp(&a.severity)
            .then_with(|| a.rule.cmp(&b.rule))
            .then_with(|| a.task_id.cmp(&b.task_id))
    });
    let status = if findings
        .iter()
        .any(|f| f.rule == RiskRule::NoActionableWork)
    {
        RiskStatus::Blocked
    } else if findings.is_empty() {
        RiskStatus::NoRuleFired
    } else {
        RiskStatus::AtRisk
    };
    RiskAssessment {
        status,
        findings,
        not_evaluated,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> DateTime<Utc> {
        DateTime::<Utc>::UNIX_EPOCH + Duration::days(20_000)
    }

    fn task(id: &str, status: &str) -> RiskTask {
        RiskTask {
            id: id.into(),
            title: format!("Task {id}"),
            status: status.into(),
            assigned: true,
            priority: "normal".into(),
            deadline: None,
            status_since: None,
            status_reason: None,
            budget_usd: None,
            known_cost_usd: None,
        }
    }

    fn input(tasks: Vec<RiskTask>) -> RiskInput {
        RiskInput {
            project_status: "active".into(),
            tasks,
            dependencies: vec![],
            milestones: vec![],
            last_status_change: Some(now() - Duration::hours(1)),
            now: now(),
        }
    }

    #[test]
    fn overdue_task_rule() {
        let mut late = task("a", "in_progress");
        late.deadline = Some(now() - Duration::days(3));
        let mut late_unowned = task("b", "ready");
        late_unowned.deadline = Some(now() - Duration::hours(5));
        late_unowned.assigned = false;
        let mut done_late = task("c", "completed");
        done_late.deadline = Some(now() - Duration::days(3));
        let mut future = task("d", "in_progress");
        future.deadline = Some(now() + Duration::days(1));
        let f = rule_overdue_task(&input(vec![late, late_unowned, done_late, future]));
        assert_eq!(f.len(), 2);
        assert_eq!(f[0].severity, Severity::Medium);
        assert!(f[0].message.contains("3 days past its deadline"));
        assert_eq!(f[1].severity, Severity::High);
        assert!(f[1].message.contains("nobody is assigned"));
    }

    #[test]
    fn failed_task_rule_escalates_when_work_depends_on_it() {
        let mut failed = task("a", "failed");
        failed.status_reason = Some("tests do not pass".into());
        let mut i = input(vec![failed, task("b", "ready"), task("c", "failed")]);
        i.dependencies = vec![RiskDependency {
            task_id: "b".into(),
            depends_on_id: "a".into(),
            depends_on_title: "Task a".into(),
            depends_on_status: "failed".into(),
        }];
        let f = rule_failed_task(&i);
        assert_eq!(f.len(), 2);
        assert_eq!(f[0].severity, Severity::High);
        assert!(
            f[0].message.contains("tests do not pass") && f[0].message.contains("1 unfinished")
        );
        assert_eq!(f[1].severity, Severity::Medium);
    }

    #[test]
    fn blocked_task_rule_reports_reason_and_duration() {
        let mut short = task("a", "blocked");
        short.status_since = Some(now() - Duration::hours(4));
        short.status_reason = Some("waiting for API key".into());
        let mut long = task("b", "blocked");
        long.status_since = Some(now() - Duration::days(5));
        let f = rule_blocked_task(&input(vec![short, long, task("c", "ready")]));
        assert_eq!(f.len(), 2);
        assert_eq!(f[0].severity, Severity::Medium);
        assert!(f[0].message.contains("for 4 hours: waiting for API key"));
        assert_eq!(f[1].severity, Severity::High);
        assert!(f[1].message.contains("no reason recorded"));
    }

    #[test]
    fn broken_dependency_rule_ignores_finished_dependents() {
        let mut i = input(vec![task("a", "ready"), task("b", "completed")]);
        let dep = |task: &str, status: &str| RiskDependency {
            task_id: task.into(),
            depends_on_id: "x".into(),
            depends_on_title: "Upstream".into(),
            depends_on_status: status.into(),
        };
        i.dependencies = vec![
            dep("a", "cancelled"),
            dep("b", "failed"),
            dep("a", "in_progress"),
        ];
        let f = rule_broken_dependency(&i);
        assert_eq!(f.len(), 1);
        assert!(
            f[0].message
                .contains("depends on \"Upstream\", which is cancelled")
        );
    }

    #[test]
    fn milestone_overdue_rule() {
        let mut i = input(vec![task("a", "ready")]);
        let m = |id: &str, due: i64, reached: bool| RiskMilestone {
            id: id.into(),
            name: format!("M{id}"),
            due_date: Some(now() + Duration::days(due)),
            reached_at: reached.then(now),
        };
        i.milestones = vec![m("1", -2, false), m("2", -2, true), m("3", 2, false)];
        let f = rule_milestone_overdue(&i);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].milestone_id.as_deref(), Some("1"));
        assert!(f[0].message.contains("due 2 days ago"));
    }

    #[test]
    fn stalled_rule_needs_history_and_an_active_project() {
        let mut i = input(vec![task("a", "ready")]);
        assert!(rule_stalled(&i).unwrap().is_empty());
        i.last_status_change = Some(now() - Duration::days(STALL_DAYS));
        let f = rule_stalled(&i).unwrap();
        assert_eq!(f.len(), 1);
        assert!(f[0].message.contains("7 days"));
        i.project_status = "paused".into();
        assert!(rule_stalled(&i).unwrap().is_empty());
        i.project_status = "active".into();
        i.last_status_change = None;
        assert!(rule_stalled(&i).is_err());
        i.tasks = vec![task("a", "completed")];
        assert!(rule_stalled(&i).unwrap().is_empty());
    }

    #[test]
    fn no_actionable_work_rule() {
        let stuck = input(vec![
            task("a", "blocked"),
            task("b", "failed"),
            task("c", "completed"),
        ]);
        let f = rule_no_actionable_work(&stuck);
        assert_eq!(f.len(), 1);
        assert!(f[0].message.contains("1 blocked, 1 failed"));
        let moving = input(vec![task("a", "blocked"), task("b", "ready")]);
        assert!(rule_no_actionable_work(&moving).is_empty());
        let done = input(vec![task("a", "completed")]);
        assert!(rule_no_actionable_work(&done).is_empty());
    }

    #[test]
    fn over_budget_rule_needs_both_numbers() {
        let mut over = task("a", "in_progress");
        over.budget_usd = Some(5.0);
        over.known_cost_usd = Some(7.5);
        let mut within = task("b", "in_progress");
        within.budget_usd = Some(5.0);
        within.known_cost_usd = Some(4.0);
        let mut unknown_cost = task("c", "in_progress");
        unknown_cost.budget_usd = Some(5.0);
        let f = rule_over_budget(&input(vec![over, within, unknown_cost]));
        assert_eq!(f.len(), 1);
        assert!(
            f[0].message
                .contains("at least $7.50 against a budget of $5.00")
        );
    }

    #[test]
    fn assessment_status() {
        let empty = RiskInput {
            tasks: vec![],
            ..input(vec![])
        };
        assert_eq!(assess(&empty).status, RiskStatus::NoData);
        assert_eq!(
            assess(&input(vec![task("a", "ready")])).status,
            RiskStatus::NoRuleFired
        );
        let a = assess(&input(vec![task("a", "failed"), task("b", "ready")]));
        assert_eq!(a.status, RiskStatus::AtRisk);
        let a = assess(&input(vec![task("a", "blocked")]));
        assert_eq!(a.status, RiskStatus::Blocked);
        assert_eq!(a.findings[0].severity, Severity::High);
        let mut i = input(vec![task("a", "ready")]);
        i.last_status_change = None;
        let a = assess(&i);
        assert_eq!(a.status, RiskStatus::NoRuleFired);
        assert_eq!(a.not_evaluated.len(), 1);
    }

    #[test]
    fn every_rule_is_documented() {
        for r in RiskRule::ALL {
            assert!(!r.code().is_empty() && !r.description().is_empty());
        }
    }
}
