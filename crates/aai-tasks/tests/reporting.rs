//! Scheduler proposals and progress reports through the service, against a real database.

mod common;

use aai_core::CoreError;
use aai_core::id::{CompanyId, EmployeeId, ProjectId, TaskId};
use aai_tasks::{
    Candidate, NewProject, NewTask, Priority, ProgressBasis, ProjectStatus, RiskKind, Task,
    TaskError, TaskSpec, TaskStatus, Transition, WorkforceView,
};
use chrono::{Duration, Utc};
use common::{Fx, passing};

struct FakeWorkforce {
    people: Vec<Candidate>,
}

#[async_trait::async_trait]
impl WorkforceView for FakeWorkforce {
    async fn candidates(&self, _company: CompanyId) -> Result<Vec<Candidate>, CoreError> {
        Ok(self.people.clone())
    }
}

struct BrokenWorkforce;

#[async_trait::async_trait]
impl WorkforceView for BrokenWorkforce {
    async fn candidates(&self, _company: CompanyId) -> Result<Vec<Candidate>, CoreError> {
        Err(CoreError::Internal("org service down".into()))
    }
}

fn candidate(employee: EmployeeId, skills: &[&str], max: u32) -> Candidate {
    Candidate {
        employee,
        department: None,
        skills: skills.iter().map(|s| s.to_string()).collect(),
        tools: vec![],
        capabilities: vec![],
        available: true,
        max_concurrent_tasks: max,
        external_load: 0,
    }
}

async fn ready_task(fx: &Fx, title: &str, priority: Priority, skills: &[&str]) -> Task {
    let mut new = fx.new_task(title);
    new.priority = priority;
    new.status = Some(TaskStatus::Ready);
    new.spec.required_skills = skills.iter().map(|s| s.to_string()).collect();
    fx.svc.create_task(new).await.unwrap()
}

async fn project_task(
    fx: &Fx,
    project: ProjectId,
    title: &str,
    effort: f64,
    criteria: &[&str],
    deps: &[TaskId],
) -> Task {
    let mut new: NewTask = fx.new_task(title);
    new.project = Some(project);
    new.dependencies = deps.to_vec();
    new.spec = TaskSpec {
        estimated_effort: Some(effort),
        acceptance_criteria: criteria.iter().map(|c| c.to_string()).collect(),
        ..Default::default()
    };
    fx.svc.create_task(new).await.unwrap()
}

#[tokio::test]
async fn scheduler_proposes_ready_work_within_capacity_and_applying_it_drains_the_queue() {
    let fx = Fx::new().await;
    let ada = fx.add_employee("Ada").await;
    let grace = fx.add_employee("Grace").await;
    let workforce = FakeWorkforce {
        people: vec![
            candidate(ada, &["rust"], 2),
            candidate(grace, &["rust", "sql"], 2),
        ],
    };

    let urgent = ready_task(&fx, "urgent", Priority::Critical, &["rust", "sql"]).await;
    let normal = ready_task(&fx, "normal", Priority::Normal, &["rust"]).await;
    let low = ready_task(&fx, "low", Priority::Low, &["rust"]).await;
    let backlog = fx.task("not ready").await;
    let dep_blocked = fx
        .task_depending_on("waiting on backlog", &[backlog.id])
        .await;
    // Ada is already busy with one task: the database, not the caller, says so.
    let busy = fx.task("busy").await;
    fx.start(busy.id, ada).await;

    let plan = fx
        .svc
        .next_assignments(fx.company, &workforce, 10)
        .await
        .unwrap();
    assert_eq!(
        plan.iter().map(|p| p.task).collect::<Vec<_>>(),
        vec![urgent.id, normal.id, low.id],
        "priority order"
    );
    assert_eq!(plan[0].employee, grace, "full skill coverage wins");
    assert_eq!(
        plan[1].employee, ada,
        "then equal load (1 of 2 each), tie broken by employee id"
    );
    assert_eq!(plan[2].employee, grace, "ada is now full");
    assert!(
        !plan
            .iter()
            .any(|p| p.task == backlog.id || p.task == dep_blocked.id)
    );
    assert!(plan.iter().all(|p| p.load_after <= p.max_concurrent_tasks));

    // Proposals are read-only.
    assert_eq!(fx.status(urgent.id).await, TaskStatus::Ready);
    assert_eq!(
        fx.svc
            .next_assignments(fx.company, &workforce, 1)
            .await
            .unwrap()
            .len(),
        1
    );

    // Applying them uses up capacity; nothing is ever proposed twice or beyond capacity.
    for p in &plan {
        fx.svc.assign(p.task, p.employee).await.unwrap();
    }
    let extra = ready_task(&fx, "extra", Priority::Normal, &["rust"]).await;
    let plan = fx
        .svc
        .next_assignments(fx.company, &workforce, 10)
        .await
        .unwrap();
    assert!(plan.is_empty(), "everyone is at capacity: {plan:?}");

    // Finishing work frees a slot.
    fx.go(urgent.id, TaskStatus::InProgress).await;
    fx.svc.complete(urgent.id, passing(0)).await.unwrap();
    let plan = fx
        .svc
        .next_assignments(fx.company, &workforce, 10)
        .await
        .unwrap();
    assert_eq!(plan.len(), 1);
    assert_eq!((plan[0].task, plan[0].employee), (extra.id, grace));
}

#[tokio::test]
async fn scheduler_only_hands_out_work_from_active_projects() {
    let fx = Fx::new().await;
    let ada = fx.add_employee("Ada").await;
    let workforce = FakeWorkforce {
        people: vec![candidate(ada, &[], 10)],
    };
    let project = fx
        .svc
        .create_project(NewProject::new(fx.company, "P"))
        .await
        .unwrap();
    let mut new = fx.new_task("in project");
    new.project = Some(project.id);
    new.status = Some(TaskStatus::Ready);
    let in_project = fx.svc.create_task(new).await.unwrap();
    let loose = ready_task(&fx, "no project", Priority::Low, &[]).await;

    let plan = fx
        .svc
        .next_assignments(fx.company, &workforce, 10)
        .await
        .unwrap();
    assert_eq!(
        plan.iter().map(|p| p.task).collect::<Vec<_>>(),
        vec![loose.id],
        "a project still in planning is not scheduled"
    );

    fx.svc
        .set_project_status(project.id, ProjectStatus::Active)
        .await
        .unwrap();
    assert_eq!(
        fx.svc
            .next_assignments(fx.company, &workforce, 10)
            .await
            .unwrap()
            .len(),
        2
    );

    fx.svc
        .set_project_status(project.id, ProjectStatus::Paused)
        .await
        .unwrap();
    let plan = fx
        .svc
        .next_assignments(fx.company, &workforce, 10)
        .await
        .unwrap();
    assert!(!plan.iter().any(|p| p.task == in_project.id));
}

#[tokio::test]
async fn scheduler_surfaces_workforce_failures() {
    let fx = Fx::new().await;
    ready_task(&fx, "t", Priority::Normal, &[]).await;
    let err = fx
        .svc
        .next_assignments(fx.company, &BrokenWorkforce, 5)
        .await
        .unwrap_err();
    assert!(
        matches!(err, TaskError::Workforce(_)) && err.to_string().contains("org service down"),
        "{err}"
    );
    assert_eq!(CoreError::from(err).code(), "internal");
    assert!(
        fx.svc
            .next_assignments(fx.company, &BrokenWorkforce, 0)
            .await
            .unwrap()
            .is_empty()
    );
    let missing = fx
        .svc
        .next_assignments(CompanyId::new(), &BrokenWorkforce, 5)
        .await
        .unwrap_err();
    assert!(matches!(
        missing,
        TaskError::NotFound {
            entity: "company",
            ..
        }
    ));
}

#[tokio::test]
async fn project_progress_comes_from_task_state_only() {
    let fx = Fx::new().await;
    let ada = fx.add_employee("Ada").await;
    let project = fx
        .svc
        .create_project(NewProject::new(fx.company, "P"))
        .await
        .unwrap();

    let empty = fx.svc.project_progress(project.id).await.unwrap();
    assert_eq!(empty.completion, None, "no tasks: neither 0% nor 100%");
    assert_eq!(empty.counts.total, 0);

    let design = project_task(&fx, project.id, "design", 2.0, &["approved"], &[]).await;
    let build = project_task(&fx, project.id, "build", 5.0, &[], &[design.id]).await;
    let test = project_task(&fx, project.id, "test", 3.0, &[], &[build.id]).await;
    let chore = project_task(&fx, project.id, "chore", 0.0, &[], &[]).await;
    // A task outside the project must not leak into this report.
    fx.task("unrelated").await;

    let p = fx.svc.project_progress(project.id).await.unwrap();
    let c = p.completion.unwrap();
    assert_eq!(
        (c.basis, c.done, c.total, c.percent),
        (ProgressBasis::Effort, 0.0, 10.0, 0.0)
    );
    assert_eq!((p.counts.total, p.counts.remaining), (4, 4));

    fx.finish(design.id, ada).await;
    fx.finish(chore.id, ada).await;
    let p = fx.svc.project_progress(project.id).await.unwrap();
    let c = p.completion.unwrap();
    assert!(
        (c.percent - 20.0).abs() < 1e-9,
        "2 of 10 effort units, not 2 of 4 tasks: {c:?}"
    );
    assert_eq!(
        (
            p.counts.completed,
            p.counts.verified_completions,
            p.counts.unverified_completions
        ),
        (2, 1, 1)
    );
    assert_eq!(
        p.counts.by_status[&TaskStatus::Ready],
        1,
        "build was promoted"
    );
    assert!(p.risks.is_empty());

    // Failure upstream shows up as risks, with the stalled work listed.
    fx.start(build.id, ada).await;
    fx.svc
        .transition(
            build.id,
            Transition::to(TaskStatus::Failed).with_reason("compiler bug"),
        )
        .await
        .unwrap();
    let p = fx.svc.project_progress(project.id).await.unwrap();
    assert_eq!((p.counts.failed, p.counts.blocked), (1, 1));
    let kinds: Vec<RiskKind> = p.risks.iter().map(|r| r.kind).collect();
    assert!(
        kinds.contains(&RiskKind::FailedTask) && kinds.contains(&RiskKind::BlockedChain),
        "{kinds:?}"
    );
    let chain = p
        .risks
        .iter()
        .find(|r| r.kind == RiskKind::BlockedChain)
        .unwrap();
    assert_eq!(
        (chain.task, chain.affected.clone()),
        (build.id, vec![test.id])
    );
    assert!(p.risks.iter().any(|r| r.message.contains("compiler bug")));
    assert!(
        (p.completion.unwrap().percent - 20.0).abs() < 1e-9,
        "failing work is not progress"
    );

    // An unestimated task switches the basis, and the report says so.
    let mut unsized_task = fx.new_task("unsized");
    unsized_task.project = Some(project.id);
    unsized_task.deadline = Some(Utc::now() - Duration::days(2));
    let overdue = fx.svc.create_task(unsized_task).await.unwrap();
    let p = fx.svc.project_progress(project.id).await.unwrap();
    let c = p.completion.unwrap();
    assert_eq!(
        (c.basis, c.done, c.total),
        (ProgressBasis::TaskCount, 2.0, 5.0)
    );
    let late = p.risks.iter().find(|r| r.task == overdue.id).unwrap();
    assert_eq!(late.kind, RiskKind::UnassignedPastDeadline);
    assert_eq!(p.counts.overdue, 1);

    assert!(matches!(
        fx.svc.project_progress(ProjectId::new()).await.unwrap_err(),
        TaskError::NotFound {
            entity: "project",
            ..
        }
    ));
}

#[tokio::test]
async fn company_stats_and_employee_workload() {
    let fx = Fx::new().await;
    let ada = fx.add_employee("Ada").await;
    let grace = fx.add_employee("Grace").await;
    fx.svc
        .create_project(NewProject::new(fx.company, "P1"))
        .await
        .unwrap();
    let mut active = NewProject::new(fx.company, "P2");
    active.status = Some(ProjectStatus::Active);
    fx.svc.create_project(active).await.unwrap();

    let empty = fx.svc.company_task_stats(fx.company).await.unwrap();
    assert_eq!((empty.counts.total, empty.completion), (0, None));
    assert_eq!(
        (
            empty.projects_by_status[&ProjectStatus::Planning],
            empty.projects_by_status[&ProjectStatus::Active]
        ),
        (1, 1)
    );
    assert!(
        fx.svc
            .employee_workload(fx.company)
            .await
            .unwrap()
            .is_empty()
    );

    let done = fx.task("done").await;
    fx.finish(done.id, ada).await;
    let doing = fx.task("doing").await;
    fx.start(doing.id, ada).await;
    let reviewing = fx.task("reviewing").await;
    fx.start(reviewing.id, grace).await;
    fx.go(reviewing.id, TaskStatus::Reviewing).await;
    let queued = fx.task("queued").await;
    fx.go(queued.id, TaskStatus::Ready).await;
    fx.task("backlog").await;

    let stats = fx.svc.company_task_stats(fx.company).await.unwrap();
    assert_eq!(
        (
            stats.counts.total,
            stats.counts.completed,
            stats.counts.in_flight,
            stats.counts.remaining
        ),
        (5, 1, 2, 4)
    );
    assert_eq!(stats.ready_unassigned, 1);
    let c = stats.completion.unwrap();
    assert_eq!(c.basis, ProgressBasis::TaskCount);
    assert!((c.percent - 20.0).abs() < 1e-9);

    let load = fx.svc.employee_workload(fx.company).await.unwrap();
    assert_eq!(load.len(), 2);
    let a = load.iter().find(|l| l.employee == ada).unwrap();
    assert_eq!((a.active, a.in_progress, a.completed), (1, 1, 1));
    let g = load.iter().find(|l| l.employee == grace).unwrap();
    assert_eq!((g.active, g.reviewing), (1, 1));

    assert!(matches!(
        fx.svc
            .company_task_stats(CompanyId::new())
            .await
            .unwrap_err(),
        TaskError::NotFound { .. }
    ));
}
