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
mod tests {
    use super::*;
    use crate::model::TaskSpec;
    use crate::status::Priority;
    use chrono::{DateTime, Duration, Utc};

    fn task(title: &str, priority: Priority, skills: &[&str]) -> Task {
        let now = Utc::now();
        Task {
            id: TaskId::new(),
            company: CompanyId::new(),
            project: None,
            parent: None,
            department: None,
            assignee: None,
            title: title.into(),
            description: String::new(),
            priority,
            status: TaskStatus::Ready,
            status_reason: None,
            spec: TaskSpec {
                required_skills: skills.iter().map(|s| s.to_string()).collect(),
                ..Default::default()
            },
            result: None,
            deadline: None,
            created_at: now,
            updated_at: now,
            completed_at: None,
            milestone: None,
            category: Default::default(),
            phase: None,
            custom_status: None,
            responsible_manager: None,
            progress_note: None,
            started_at: None,
            status_changed_at: None,
            active_micros: 0,
            rank: 0,
            pause: None,
        }
    }

    fn person(skills: &[&str], max: u32) -> Candidate {
        Candidate {
            employee: EmployeeId::new(),
            department: None,
            skills: skills.iter().map(|s| s.to_string()).collect(),
            tools: vec![],
            capabilities: vec![],
            available: true,
            max_concurrent_tasks: max,
            external_load: 0,
        }
    }

    fn at(t: &mut Task, created: DateTime<Utc>) {
        t.created_at = created;
    }

    #[test]
    fn orders_by_priority_then_deadline_then_age() {
        let base = Utc::now();
        let mut low_old = task("low old", Priority::Low, &[]);
        at(&mut low_old, base - Duration::days(30));
        let mut normal_late = task("normal, late deadline", Priority::Normal, &[]);
        normal_late.deadline = Some(base + Duration::days(9));
        let mut normal_soon = task("normal, soon", Priority::Normal, &[]);
        normal_soon.deadline = Some(base + Duration::days(1));
        let mut normal_none_old = task("normal, no deadline, old", Priority::Normal, &[]);
        at(&mut normal_none_old, base - Duration::days(5));
        let mut normal_none_new = task("normal, no deadline, new", Priority::Normal, &[]);
        at(&mut normal_none_new, base - Duration::days(1));
        let critical = task("critical", Priority::Critical, &[]);

        let tasks = vec![
            low_old,
            normal_none_new,
            normal_late,
            critical,
            normal_none_old,
            normal_soon,
        ];
        let worker = person(&[], 10);
        let plan = plan_assignments(&tasks, &[worker], &HashMap::new(), 10);
        let titles: Vec<&str> = plan
            .iter()
            .map(|p| {
                tasks
                    .iter()
                    .find(|t| t.id == p.task)
                    .unwrap()
                    .title
                    .as_str()
            })
            .collect();
        assert_eq!(
            titles,
            vec![
                "critical",
                "normal, soon",
                "normal, late deadline",
                "normal, no deadline, old",
                "normal, no deadline, new",
                "low old"
            ]
        );
    }

    #[test]
    fn prefers_skill_coverage_and_reports_gaps() {
        let t = task("build api", Priority::Normal, &["Rust", "sql", "docs"]);
        let generalist = person(&["rust"], 5);
        let expert = person(&["RUST", " SQL "], 5);
        let outsider = person(&["marketing"], 5);
        let plan = plan_assignments(
            std::slice::from_ref(&t),
            &[generalist, expert.clone(), outsider],
            &HashMap::new(),
            5,
        );
        assert_eq!(plan.len(), 1);
        assert_eq!(plan[0].employee, expert.employee);
        assert!((plan[0].skill_coverage - 2.0 / 3.0).abs() < 1e-9);
        assert_eq!(plan[0].missing_skills, vec!["docs".to_string()]);
    }

    #[test]
    fn nobody_with_a_relevant_skill_means_no_assignment() {
        let t = task("compose symphony", Priority::Critical, &["music"]);
        let plan = plan_assignments(&[t], &[person(&["rust"], 5)], &HashMap::new(), 5);
        assert!(
            plan.is_empty(),
            "a task is never forced on an unqualified employee"
        );
    }

    #[test]
    fn spreads_work_fairly_among_equals() {
        let tasks: Vec<Task> = (0..6)
            .map(|i| task(&format!("t{i}"), Priority::Normal, &["rust"]))
            .collect();
        let team = [
            person(&["rust"], 4),
            person(&["rust"], 4),
            person(&["rust"], 4),
        ];
        let plan = plan_assignments(&tasks, &team, &HashMap::new(), 10);
        assert_eq!(plan.len(), 6);
        for member in &team {
            assert_eq!(
                plan.iter()
                    .filter(|p| p.employee == member.employee)
                    .count(),
                2
            );
        }
    }

    #[test]
    fn existing_workload_and_relative_capacity_steer_the_choice() {
        let busy = person(&["rust"], 4);
        let idle = person(&["rust"], 4);
        let workload = HashMap::from([(busy.employee, 3)]);
        let t = task("t", Priority::Normal, &["rust"]);
        let plan = plan_assignments(
            std::slice::from_ref(&t),
            &[busy.clone(), idle.clone()],
            &workload,
            1,
        );
        assert_eq!(plan[0].employee, idle.employee);
        assert_eq!(plan[0].load_after, 1);

        // 2 of 10 is a lighter load than 1 of 2.
        let big = person(&["rust"], 10);
        let small = person(&["rust"], 2);
        let workload = HashMap::from([(big.employee, 2), (small.employee, 1)]);
        let plan = plan_assignments(&[t], &[small, big.clone()], &workload, 1);
        assert_eq!(plan[0].employee, big.employee);
    }

    #[test]
    fn capacity_is_never_exceeded() {
        let tasks: Vec<Task> = (0..10)
            .map(|i| task(&format!("t{i}"), Priority::Normal, &[]))
            .collect();
        let a = person(&[], 2);
        let mut b = person(&[], 3);
        b.external_load = 1;
        let zero = person(&[], 0);
        let workload = HashMap::from([(a.employee, 1)]);
        let plan = plan_assignments(&tasks, &[a.clone(), b.clone(), zero.clone()], &workload, 10);
        assert_eq!(plan.iter().filter(|p| p.employee == a.employee).count(), 1);
        assert_eq!(plan.iter().filter(|p| p.employee == b.employee).count(), 2);
        assert_eq!(
            plan.iter().filter(|p| p.employee == zero.employee).count(),
            0
        );
        assert_eq!(
            plan.len(),
            3,
            "remaining tasks stay unassigned rather than overloading anyone"
        );
        assert!(plan.iter().all(|p| p.load_after <= p.max_concurrent_tasks));
    }

    #[test]
    fn no_duplicate_assignments_even_with_duplicate_inputs() {
        let t = task("once", Priority::Normal, &[]);
        let p = person(&[], 5);
        let plan = plan_assignments(
            &[t.clone(), t.clone()],
            &[p.clone(), p.clone()],
            &HashMap::new(),
            10,
        );
        assert_eq!(plan.len(), 1);
        assert_eq!(plan[0].load_after, 1);
    }

    #[test]
    fn unavailable_assigned_and_non_ready_are_skipped() {
        let mut off = person(&[], 5);
        off.available = false;
        let on = person(&[], 5);
        let ready = task("ready", Priority::Normal, &[]);
        let mut owned = task("owned", Priority::Critical, &[]);
        owned.assignee = Some(EmployeeId::new());
        let mut planned = task("planned", Priority::Critical, &[]);
        planned.status = TaskStatus::Planned;
        let plan = plan_assignments(
            &[owned, planned, ready.clone()],
            &[off, on.clone()],
            &HashMap::new(),
            10,
        );
        assert_eq!(plan.len(), 1);
        assert_eq!((plan[0].task, plan[0].employee), (ready.id, on.employee));
    }

    #[test]
    fn department_tools_and_capabilities_are_hard_requirements() {
        let eng = DepartmentId::new();
        let mut t = task("deploy", Priority::Normal, &[]);
        t.department = Some(eng);
        t.spec.required_tools = vec!["Shell".into()];
        t.spec.required_capabilities = vec!["vision".into()];

        let wrong_dept = Candidate {
            tools: vec!["shell".into()],
            capabilities: vec!["vision".into()],
            ..person(&[], 5)
        };
        let no_tool = Candidate {
            department: Some(eng),
            capabilities: vec!["vision".into()],
            ..person(&[], 5)
        };
        let no_cap = Candidate {
            department: Some(eng),
            tools: vec!["shell".into()],
            ..person(&[], 5)
        };
        let fit = Candidate {
            department: Some(eng),
            tools: vec!["shell".into(), "browser".into()],
            capabilities: vec!["Vision".into()],
            ..person(&[], 5)
        };
        let plan = plan_assignments(
            std::slice::from_ref(&t),
            &[wrong_dept.clone(), no_tool.clone(), no_cap.clone()],
            &HashMap::new(),
            5,
        );
        assert!(plan.is_empty());
        let plan = plan_assignments(
            &[t],
            &[wrong_dept, no_tool, no_cap, fit.clone()],
            &HashMap::new(),
            5,
        );
        assert_eq!(plan[0].employee, fit.employee);
    }

    #[test]
    fn limit_caps_the_plan_and_keeps_the_most_urgent() {
        let low = task("low", Priority::Low, &[]);
        let high = task("high", Priority::High, &[]);
        let plan = plan_assignments(&[low, high.clone()], &[person(&[], 5)], &HashMap::new(), 1);
        assert_eq!(plan.len(), 1);
        assert_eq!(plan[0].task, high.id);
        assert!(plan_assignments(&[high], &[person(&[], 5)], &HashMap::new(), 0).is_empty());
    }
}
