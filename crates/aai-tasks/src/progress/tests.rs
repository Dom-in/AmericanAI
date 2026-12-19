use super::*;
use crate::graph::GraphNode;
use crate::model::{Evidence, EvidenceKind, FailureCategory, FailureInfo, TaskResult, TaskSpec};
use chrono::Duration;

struct World {
    company: CompanyId,
    project: ProjectId,
    tasks: Vec<Task>,
    edges: Vec<(TaskId, TaskId)>,
    now: DateTime<Utc>,
}

impl World {
    fn new() -> Self {
        Self {
            company: CompanyId::new(),
            project: ProjectId::new(),
            tasks: vec![],
            edges: vec![],
            now: Utc::now(),
        }
    }

    fn add(&mut self, title: &str, status: TaskStatus, effort: Option<f64>) -> TaskId {
        let id = TaskId::new();
        self.tasks.push(Task {
            id,
            company: self.company,
            project: Some(self.project),
            parent: None,
            department: None,
            assignee: None,
            title: title.into(),
            description: String::new(),
            priority: Priority::Normal,
            status,
            status_reason: None,
            spec: TaskSpec {
                estimated_effort: effort,
                ..Default::default()
            },
            result: None,
            deadline: None,
            created_at: self.now,
            updated_at: self.now,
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
        });
        id
    }

    fn edit(&mut self, id: TaskId, f: impl FnOnce(&mut Task)) {
        f(self.tasks.iter_mut().find(|t| t.id == id).unwrap());
    }

    fn graph(&self) -> DependencyGraph {
        let nodes = self.tasks.iter().map(|t| GraphNode {
            id: t.id,
            company: t.company,
            status: t.status,
            effort: t.spec.estimated_effort,
        });
        DependencyGraph::from_parts(nodes, self.edges.iter().copied()).unwrap()
    }

    fn progress(&self) -> ProjectProgress {
        compute_project_progress(self.project, &self.tasks, &self.graph(), self.now)
    }
}

#[test]
fn project_without_tasks_reports_no_percentage() {
    let w = World::new();
    let p = w.progress();
    assert_eq!(p.completion, None);
    assert_eq!(p.percent_complete(), None);
    assert_eq!(p.counts.total, 0);
    assert_eq!(p.counts.by_status.len(), TaskStatus::ALL.len());
    assert!(p.counts.by_status.values().all(|n| *n == 0));
    assert!(p.risks.is_empty());
}

#[test]
fn project_with_only_cancelled_tasks_reports_no_percentage() {
    let mut w = World::new();
    w.add("dropped", TaskStatus::Cancelled, Some(3.0));
    let p = w.progress();
    assert_eq!(p.completion, None);
    assert_eq!(p.counts.cancelled, 1);
    assert_eq!(p.counts.remaining, 0);
}

#[test]
fn percent_is_weighted_by_effort_when_every_task_is_estimated() {
    let mut w = World::new();
    w.add("big", TaskStatus::Completed, Some(8.0));
    w.add("small", TaskStatus::InProgress, Some(1.0));
    w.add("small2", TaskStatus::Backlog, Some(1.0));
    w.add("cancelled", TaskStatus::Cancelled, Some(100.0));
    let c = w.progress().completion.unwrap();
    assert_eq!(c.basis, ProgressBasis::Effort);
    assert_eq!((c.done, c.total), (8.0, 10.0));
    assert!((c.percent - 80.0).abs() < 1e-9);
}

#[test]
fn percent_falls_back_to_task_count_when_an_estimate_is_missing() {
    let mut w = World::new();
    w.add("big", TaskStatus::Completed, Some(8.0));
    w.add("unknown", TaskStatus::InProgress, None);
    w.add("small", TaskStatus::Backlog, Some(1.0));
    w.add("failed", TaskStatus::Failed, Some(1.0));
    let c = w.progress().completion.unwrap();
    assert_eq!(c.basis, ProgressBasis::TaskCount);
    assert_eq!((c.done, c.total), (1.0, 4.0));
    assert!((c.percent - 25.0).abs() < 1e-9);
}

#[test]
fn all_zero_estimates_fall_back_to_task_count() {
    let mut w = World::new();
    w.add("a", TaskStatus::Completed, Some(0.0));
    w.add("b", TaskStatus::Backlog, Some(0.0));
    let c = w.progress().completion.unwrap();
    assert_eq!(c.basis, ProgressBasis::TaskCount);
    assert!((c.percent - 50.0).abs() < 1e-9);
}

#[test]
fn parents_are_represented_by_their_subtasks() {
    let mut w = World::new();
    let parent = w.add("epic", TaskStatus::InProgress, Some(10.0));
    let a = w.add("part a", TaskStatus::Completed, Some(6.0));
    let b = w.add("part b", TaskStatus::InProgress, Some(4.0));
    let dropped = w.add("part c", TaskStatus::Cancelled, Some(50.0));
    for id in [a, b, dropped] {
        w.edit(id, |t| t.parent = Some(parent));
    }
    let c = w.progress().completion.unwrap();
    assert_eq!(
        (c.done, c.total),
        (6.0, 10.0),
        "the parent's own 10 must not be added on top"
    );

    // A parent whose subtasks were all cancelled counts as itself again.
    w.edit(a, |t| t.status = TaskStatus::Cancelled);
    w.edit(b, |t| t.status = TaskStatus::Cancelled);
    let c = w.progress().completion.unwrap();
    assert_eq!((c.done, c.total), (0.0, 10.0));
}

#[test]
fn counts_and_verification_are_tallied() {
    let mut w = World::new();
    let verified = w.add("verified", TaskStatus::Completed, None);
    w.edit(verified, |t| {
        t.spec.acceptance_criteria = vec!["works".into()];
        t.result = Some(TaskResult {
            evidence: vec![Evidence {
                criterion_index: Some(0),
                kind: EvidenceKind::Test,
                description: "suite".into(),
                passed: true,
                verified_by: None,
                reference: None,
            }],
            ..Default::default()
        });
    });
    w.add("claimed", TaskStatus::Completed, None);
    w.add("f", TaskStatus::Failed, None);
    w.add("b", TaskStatus::Blocked, None);
    w.add("r", TaskStatus::Reviewing, None);
    w.add("c", TaskStatus::Cancelled, None);
    let c = w.progress().counts;
    assert_eq!(c.total, 6);
    assert_eq!(
        (
            c.completed,
            c.verified_completions,
            c.unverified_completions
        ),
        (2, 1, 1)
    );
    assert_eq!(
        (c.failed, c.blocked, c.cancelled, c.in_flight),
        (1, 1, 1, 1)
    );
    assert_eq!(c.remaining, 3);
    assert_eq!(c.by_status[&TaskStatus::Completed], 2);
    assert_eq!(c.by_status[&TaskStatus::Ready], 0);
    assert_eq!(c.by_status.values().sum::<usize>(), c.total);
}

#[test]
fn overdue_tasks_are_risks_and_unowned_ones_are_worse() {
    let mut w = World::new();
    let now = w.now;
    let owned = w.add("owned late", TaskStatus::InProgress, None);
    w.edit(owned, |t| {
        t.deadline = Some(now - Duration::days(2));
        t.assignee = Some(EmployeeId::new());
    });
    let orphan = w.add("orphan late", TaskStatus::Ready, None);
    w.edit(orphan, |t| t.deadline = Some(now - Duration::hours(3)));
    let done = w.add("done late", TaskStatus::Completed, None);
    w.edit(done, |t| t.deadline = Some(now - Duration::days(9)));
    let future = w.add("on time", TaskStatus::Ready, None);
    w.edit(future, |t| t.deadline = Some(now + Duration::days(1)));

    let p = w.progress();
    assert_eq!(p.counts.overdue, 2);
    assert_eq!(p.risks.len(), 2);
    assert_eq!(
        p.risks[0].kind,
        RiskKind::UnassignedPastDeadline,
        "most severe first"
    );
    assert_eq!(p.risks[0].task, orphan);
    assert!(
        p.risks[0].message.contains("3 hours"),
        "{}",
        p.risks[0].message
    );
    assert_eq!(p.risks[1].kind, RiskKind::OverdueTask);
    assert_eq!(p.risks[1].severity, RiskSeverity::Medium);
    assert!(p.risks[1].message.contains("2 days"));
}

#[test]
fn failed_task_and_its_blocked_chain_are_reported_once() {
    let mut w = World::new();
    let root = w.add("schema", TaskStatus::Failed, None);
    w.edit(root, |t| {
        t.result = Some(TaskResult {
            failure: Some(FailureInfo {
                category: FailureCategory::Tool,
                message: "migration tool crashed".into(),
            }),
            ..Default::default()
        })
    });
    let mid = w.add("api", TaskStatus::Blocked, None);
    let leaf = w.add("ui", TaskStatus::Planned, None);
    w.add("unrelated", TaskStatus::Ready, None);
    w.edges = vec![(mid, root), (leaf, mid)];

    let p = w.progress();
    let failed: Vec<&Risk> = p
        .risks
        .iter()
        .filter(|r| r.kind == RiskKind::FailedTask)
        .collect();
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].affected, vec![mid]);
    assert_eq!(failed[0].severity, RiskSeverity::High);
    assert!(failed[0].message.contains("migration tool crashed"));

    let chains: Vec<&Risk> = p
        .risks
        .iter()
        .filter(|r| r.kind == RiskKind::BlockedChain)
        .collect();
    assert_eq!(
        chains.len(),
        1,
        "the blocked middle task is a victim, not a second root: {chains:?}"
    );
    assert_eq!(chains[0].task, root);
    assert_eq!(chains[0].affected, vec![mid, leaf]);
    assert!(chains[0].message.contains("2 downstream"));
}

#[test]
fn manually_blocked_task_is_a_chain_root_even_alone() {
    let mut w = World::new();
    let blocked = w.add("await legal", TaskStatus::Blocked, None);
    w.edit(blocked, |t| {
        t.status_reason = Some(crate::model::StatusReason::manual("waiting for counsel"))
    });
    let p = w.progress();
    assert_eq!(p.risks.len(), 1);
    assert_eq!(p.risks[0].kind, RiskKind::BlockedChain);
    assert!(p.risks[0].message.contains("waiting for counsel"));
    assert!(p.risks[0].affected.is_empty());
}

#[test]
fn failure_in_another_project_that_stalls_this_one_is_reported() {
    let mut w = World::new();
    let foreign = w.add("shared infra", TaskStatus::Cancelled, None);
    w.edit(foreign, |t| t.project = Some(ProjectId::new()));
    let ours = w.add("deploy", TaskStatus::Blocked, None);
    w.edges = vec![(ours, foreign)];
    let p = w.progress();
    assert_eq!(
        p.counts.total, 1,
        "the foreign task is not counted in this project"
    );
    assert_eq!(p.risks.len(), 1);
    assert_eq!(p.risks[0].task, foreign);
    assert_eq!(p.risks[0].affected, vec![ours]);
    assert!(p.risks[0].message.contains("outside this project"));
}

#[test]
fn cancelled_task_nobody_depends_on_is_not_a_risk() {
    let mut w = World::new();
    w.add("dropped", TaskStatus::Cancelled, None);
    w.add("fine", TaskStatus::Ready, None);
    assert!(w.progress().risks.is_empty());
}

#[test]
fn employee_workload_is_tallied_per_owner() {
    let mut w = World::new();
    let now = w.now;
    let (alice, bob) = (EmployeeId::new(), EmployeeId::new());
    for (title, status, effort, who) in [
        ("a1", TaskStatus::InProgress, Some(3.0), alice),
        ("a2", TaskStatus::Assigned, None, alice),
        ("a3", TaskStatus::Completed, Some(5.0), alice),
        ("a4", TaskStatus::Blocked, Some(2.0), alice),
        ("b1", TaskStatus::Testing, Some(1.0), bob),
        ("b2", TaskStatus::Failed, None, bob),
    ] {
        let id = w.add(title, status, effort);
        w.edit(id, |t| t.assignee = Some(who));
    }
    w.add("nobody", TaskStatus::Ready, Some(9.0));
    let first = w.tasks[0].id;
    w.edit(first, |t| t.deadline = Some(now - Duration::minutes(5)));

    let load = compute_employee_workload(&w.tasks, now);
    assert_eq!(load.len(), 2);
    let a = load.iter().find(|l| l.employee == alice).unwrap();
    assert_eq!(
        (
            a.active,
            a.in_progress,
            a.assigned,
            a.blocked,
            a.completed,
            a.overdue
        ),
        (2, 1, 1, 1, 1, 1)
    );
    assert_eq!(a.remaining_effort, 5.0);
    assert_eq!(a.unestimated_open, 1);
    let b = load.iter().find(|l| l.employee == bob).unwrap();
    assert_eq!(
        (b.active, b.testing, b.failed, b.unestimated_open),
        (1, 1, 1, 1)
    );
    assert_eq!(b.remaining_effort, 1.0);
}
