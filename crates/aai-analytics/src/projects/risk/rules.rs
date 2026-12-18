//! The individual risk rules. Each reads a [`RiskInput`] and returns its findings.

use super::*;

pub(super) fn task_finding(
    rule: RiskRule,
    severity: Severity,
    t: &RiskTask,
    message: String,
) -> RiskFinding {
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
