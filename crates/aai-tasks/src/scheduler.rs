//! Assignment proposals: which Ready task should go to which employee.
//!
//! The selection logic ([`plan_assignments`]) is a pure function. The service
//! method [`TaskService::next_assignments`] only gathers its inputs: Ready
//! unassigned tasks and current workload from the database, and the people
//! from the application's [`WorkforceView`]. Nothing here writes: the caller
//! decides whether to act on a proposal by calling [`TaskService::assign`].

use crate::error::TaskError;
use crate::model::Task;
use crate::repo::TaskFilter;
use crate::service::TaskService;
use crate::status::{ProjectStatus, TaskStatus};
use aai_core::CoreError;
use aai_core::id::{CompanyId, DepartmentId, EmployeeId, ProjectId, TaskId};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

/// An employee as the scheduler sees them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Candidate {
    pub employee: EmployeeId,
    pub department: Option<DepartmentId>,
    /// Compared case-insensitively against `TaskSpec::required_skills`.
    pub skills: Vec<String>,
    /// Compared case-insensitively against `TaskSpec::required_tools`.
    pub tools: Vec<String>,
    /// Compared case-insensitively against `TaskSpec::required_capabilities`.
    pub capabilities: Vec<String>,
    /// False for anyone who must not receive work now (paused, retired, offline).
    pub available: bool,
    /// How many tasks the employee may hold at once. Zero means never assign.
    pub max_concurrent_tasks: u32,
    /// Load the task engine cannot see (conversations, non-task duties),
    /// counted against `max_concurrent_tasks` on top of their active tasks.
    pub external_load: u32,
}

/// The application's view of the workforce. Implemented by the layer that
/// knows about employees; this crate only ever sees [`Candidate`]s.
#[async_trait::async_trait]
pub trait WorkforceView: Send + Sync {
    /// Everyone in the company who could in principle be given tasks.
    async fn candidates(&self, company: CompanyId) -> Result<Vec<Candidate>, CoreError>;
}

/// A proposed (task, employee) pairing with the reasons behind it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProposedAssignment {
    pub task: TaskId,
    pub employee: EmployeeId,
    /// Fraction of the task's required skills the employee has (1.0 when none are required).
    pub skill_coverage: f64,
    /// Required skills the employee lacks.
    pub missing_skills: Vec<String>,
    /// The employee's load (active tasks + external load) if every proposal up to and including this one is accepted.
    pub load_after: u32,
    pub max_concurrent_tasks: u32,
}

/// Scheduling order: highest priority first, then earliest deadline (tasks
/// without a deadline last), then oldest, then id for determinism.
pub fn scheduling_order(a: &Task, b: &Task) -> Ordering {
    b.priority
        .cmp(&a.priority)
        .then_with(|| match (a.deadline, b.deadline) {
            (Some(x), Some(y)) => x.cmp(&y),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        })
        .then_with(|| a.created_at.cmp(&b.created_at))
        .then_with(|| a.id.cmp(&b.id))
}

fn normalized(items: &[String]) -> HashSet<String> {
    items
        .iter()
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

fn has_all(required: &[String], owned: &HashSet<String>) -> bool {
    normalized(required).is_subset(owned)
}

/// Choose assignments for the given tasks.
///
/// Tasks that are not Ready or already have an assignee are ignored. The rest
/// are taken in [`scheduling_order`]; each goes to the best eligible candidate:
///
/// * eligible = available, below `max_concurrent_tasks` (counting `workload`,
///   `external_load` and proposals made earlier in this same plan), in the
///   task's department when it has one, holding every required tool and
///   capability, and covering at least one required skill when any are required;
/// * best = highest skill coverage, then lowest load relative to capacity,
///   then lowest absolute load, then employee id.
///
/// A task with no eligible candidate is skipped, not forced on someone. Each
/// task appears at most once and no employee is ever taken beyond capacity.
/// `workload` is the number of capacity-consuming tasks each employee already holds.
pub fn plan_assignments(
    tasks: &[Task],
    candidates: &[Candidate],
    workload: &HashMap<EmployeeId, u32>,
    limit: usize,
) -> Vec<ProposedAssignment> {
    struct Slot<'a> {
        candidate: &'a Candidate,
        skills: HashSet<String>,
        tools: HashSet<String>,
        capabilities: HashSet<String>,
        load: u32,
    }

    let mut seen_employees = HashSet::new();
    let mut slots: Vec<Slot<'_>> = candidates
        .iter()
        .filter(|c| c.available && seen_employees.insert(c.employee))
        .map(|c| Slot {
            candidate: c,
            skills: normalized(&c.skills),
            tools: normalized(&c.tools),
            capabilities: normalized(&c.capabilities),
            load: workload
                .get(&c.employee)
                .copied()
                .unwrap_or(0)
                .saturating_add(c.external_load),
        })
        .collect();

    let mut seen_tasks = HashSet::new();
    let mut queue: Vec<&Task> = tasks
        .iter()
        .filter(|t| {
            t.status == TaskStatus::Ready && t.assignee.is_none() && seen_tasks.insert(t.id)
        })
        .collect();
    queue.sort_by(|a, b| scheduling_order(a, b));

    let mut plan = Vec::new();
    for task in queue {
        if plan.len() >= limit {
            break;
        }
        let required = normalized(&task.spec.required_skills);
        let mut best: Option<(usize, f64)> = None;
        for (i, slot) in slots.iter().enumerate() {
            let c = slot.candidate;
            if slot.load >= c.max_concurrent_tasks
                || task.department.is_some_and(|d| c.department != Some(d))
                || !has_all(&task.spec.required_tools, &slot.tools)
                || !has_all(&task.spec.required_capabilities, &slot.capabilities)
            {
                continue;
            }
            let coverage = if required.is_empty() {
                1.0
            } else {
                required.intersection(&slot.skills).count() as f64 / required.len() as f64
            };
            if coverage <= 0.0 {
                continue;
            }
            let better = match best {
                None => true,
                Some((j, best_coverage)) => {
                    let other = &slots[j];
                    // Cross-multiplied load ratios: no division, no rounding.
                    let ratio = (u64::from(slot.load)
                        * u64::from(other.candidate.max_concurrent_tasks))
                    .cmp(&(u64::from(other.load) * u64::from(c.max_concurrent_tasks)));
                    coverage
                        .total_cmp(&best_coverage)
                        .reverse()
                        .then(ratio)
                        .then(slot.load.cmp(&other.load))
                        .then(c.employee.cmp(&other.candidate.employee))
                        == Ordering::Less
                }
            };
            if better {
                best = Some((i, coverage));
            }
        }
        if let Some((i, coverage)) = best {
            let slot = &mut slots[i];
            slot.load += 1;
            let mut missing: Vec<String> = required.difference(&slot.skills).cloned().collect();
            missing.sort();
            plan.push(ProposedAssignment {
                task: task.id,
                employee: slot.candidate.employee,
                skill_coverage: coverage,
                missing_skills: missing,
                load_after: slot.load,
                max_concurrent_tasks: slot.candidate.max_concurrent_tasks,
            });
        }
    }
    plan
}

impl TaskService {
    /// Propose up to `limit` (task, employee) assignments for a company.
    ///
    /// Considers Ready, unassigned tasks that belong to no project or to an
    /// Active one (tasks of Planning, Paused, Completed or Cancelled projects
    /// are not handed out). Workload is counted from stored tasks (Assigned,
    /// InProgress, Reviewing, Testing). Read-only: apply a proposal with
    /// [`TaskService::assign`].
    pub async fn next_assignments(
        &self,
        company: CompanyId,
        workforce: &dyn WorkforceView,
        limit: usize,
    ) -> Result<Vec<ProposedAssignment>, TaskError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        self.require_company(company).await?;
        let candidates = workforce
            .candidates(company)
            .await
            .map_err(|e| TaskError::Workforce(e.to_string()))?;
        let schedulable_projects: HashSet<ProjectId> = self
            .projects()
            .list_by_company(company)
            .await?
            .iter()
            .filter(|p| p.status == ProjectStatus::Active)
            .map(|p| p.id)
            .collect();
        // Counted in SQL: only the per-assignee totals are needed here.
        let workload: HashMap<EmployeeId, u32> = self
            .tasks()
            .active_workload(company)
            .await?
            .into_iter()
            .collect();
        let ready: Vec<Task> = self
            .tasks()
            .list(
                &TaskFilter::company(company)
                    .with_status(TaskStatus::Ready)
                    .unassigned(),
            )
            .await?
            .into_iter()
            .filter(|t| t.project.is_none_or(|p| schedulable_projects.contains(&p)))
            .collect();
        Ok(plan_assignments(&ready, &candidates, &workload, limit))
    }
}

#[cfg(test)]
mod tests;
