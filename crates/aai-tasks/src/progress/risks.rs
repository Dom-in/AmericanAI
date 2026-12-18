//! Project risks derived from tasks and the dependency graph.

use super::*;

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

/// "3 days", "5 hours", "12 minutes".
pub(super) fn humanize(d: chrono::Duration) -> String {
    let unit = |n: i64, name: &str| format!("{n} {name}{}", if n == 1 { "" } else { "s" });
    if d.num_days() >= 1 {
        unit(d.num_days(), "day")
    } else if d.num_hours() >= 1 {
        unit(d.num_hours(), "hour")
    } else {
        unit(d.num_minutes().max(1), "minute")
    }
}
