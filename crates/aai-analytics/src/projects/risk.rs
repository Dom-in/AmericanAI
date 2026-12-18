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

mod rules;

pub use rules::*;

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
mod tests;
