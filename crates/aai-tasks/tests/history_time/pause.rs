//! Pausing and resuming projects and tasks.

use super::*;

#[tokio::test]
async fn pausing_a_project_holds_everything_in_motion_and_resume_restores_it() {
    let mut fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let other = fx.add_employee("Bob").await;
    let project = fx
        .svc
        .create_project(NewProject {
            status: Some(ProjectStatus::Active),
            ..NewProject::new(fx.company, "P")
        })
        .await
        .unwrap();
    let mk = |title: &str| NewTask {
        project: Some(project.id),
        ..fx.new_task(title)
    };
    let backlog = fx.svc.create_task(mk("backlog")).await.unwrap();
    let working = fx.svc.create_task(mk("working")).await.unwrap();
    let reviewing = fx.svc.create_task(mk("reviewing")).await.unwrap();
    let waiting = fx.svc.create_task(mk("waiting")).await.unwrap();
    let done = fx.svc.create_task(mk("done")).await.unwrap();
    let failed = fx.svc.create_task(mk("failed")).await.unwrap();
    let outside = fx.task("outside the project").await;
    fx.start(working.id, who).await;
    fx.svc
        .set_phase(working.id, Some("Researching".into()))
        .await
        .unwrap();
    fx.start(reviewing.id, other).await;
    fx.go(reviewing.id, TaskStatus::Reviewing).await;
    fx.svc
        .transition(
            waiting.id,
            Transition::to(TaskStatus::Waiting).with_reason("customer reply"),
        )
        .await
        .unwrap();
    fx.finish(done.id, who).await;
    fx.start(failed.id, who).await;
    fx.svc
        .transition(
            failed.id,
            Transition::to(TaskStatus::Failed).with_reason("boom"),
        )
        .await
        .unwrap();
    fx.drain();

    let outcome = fx
        .svc
        .pause_tasks(
            PauseScope::Project(project.id),
            Actor::Owner,
            "budget review",
        )
        .await
        .unwrap();
    let paused: Vec<TaskId> = outcome.paused.iter().map(|p| p.task).collect();
    assert_eq!(
        paused,
        vec![backlog.id, working.id, reviewing.id, waiting.id]
    );
    assert_eq!(outcome.not_held, vec![failed.id]);
    // Exactly the two that were being worked on need their runs paused.
    let active: Vec<(TaskId, Option<EmployeeId>)> = outcome
        .active()
        .iter()
        .map(|p| (p.task, p.assignee))
        .collect();
    assert_eq!(
        active,
        vec![(working.id, Some(who)), (reviewing.id, Some(other))]
    );
    assert_eq!(fx.status(done.id).await, TaskStatus::Completed);
    assert_eq!(fx.status(failed.id).await, TaskStatus::Failed);
    assert_eq!(fx.status(outside.id).await, TaskStatus::Backlog);
    assert_eq!(fx.drain_kind(EventKind::TaskStatusChanged).len(), 4);

    let held = fx.svc.get_task(working.id).await.unwrap();
    assert_eq!(held.status, TaskStatus::Paused);
    let info = held.pause.clone().unwrap();
    assert_eq!(
        (info.from, info.scope, info.by, info.reason.as_deref()),
        (
            TaskStatus::InProgress,
            PauseScope::Project(project.id),
            Actor::Owner,
            Some("budget review")
        )
    );
    assert_eq!(held.status_reason.clone().unwrap().message, "budget review");
    assert_eq!(held.effective_status(), TaskStatus::InProgress);

    // Paused work does not occupy capacity and is counted as paused.
    let load = fx.svc.employee_workload(fx.company).await.unwrap();
    let ada = load.iter().find(|w| w.employee == who).unwrap();
    assert_eq!((ada.active, ada.paused), (0, 1));
    assert_eq!(
        fx.svc
            .company_task_stats(fx.company)
            .await
            .unwrap()
            .counts
            .paused,
        4
    );

    // A paused task cannot be moved by a plain transition, only cancelled.
    let err = fx
        .svc
        .transition(working.id, Transition::to(TaskStatus::InProgress))
        .await
        .unwrap_err();
    assert!(
        matches!(&err, TaskError::Conflict(m) if m.contains("is paused by the owner")),
        "{err}"
    );
    // Pausing again changes nothing.
    let again = fx
        .svc
        .pause_tasks(PauseScope::Project(project.id), Actor::Owner, "again")
        .await
        .unwrap();
    assert!(again.paused.is_empty());
    assert_eq!(again.already_paused.len(), 4);
    assert_eq!(
        fx.svc
            .get_task(working.id)
            .await
            .unwrap()
            .pause
            .unwrap()
            .reason
            .as_deref(),
        Some("budget review"),
        "the earlier hold is kept as it was"
    );

    let resumed = fx
        .svc
        .resume_tasks(PauseScope::Project(project.id), Actor::Owner)
        .await
        .unwrap();
    assert!(resumed.still_held.is_empty());
    let back: Vec<(TaskId, TaskStatus, bool)> = resumed
        .resumed
        .iter()
        .map(|r| (r.task, r.to, r.resumes_work))
        .collect();
    assert_eq!(
        back,
        vec![
            (backlog.id, TaskStatus::Backlog, false),
            (working.id, TaskStatus::InProgress, true),
            (reviewing.id, TaskStatus::Reviewing, true),
            (waiting.id, TaskStatus::Waiting, false),
        ]
    );
    let restored = fx.svc.get_task(working.id).await.unwrap();
    assert_eq!(restored.pause, None);
    assert_eq!(restored.phase.as_deref(), Some("researching"));
    // The manual wait is a manual wait again, with its own reason.
    let w = fx.svc.get_task(waiting.id).await.unwrap();
    assert_eq!(w.status_reason.unwrap().message, "customer reply");
    let last = fx
        .svc
        .status_history(working.id)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(
        (last.from, last.to, last.cause.as_str(), last.actor),
        (
            Some(TaskStatus::Paused),
            TaskStatus::InProgress,
            "resumed",
            Actor::Owner
        )
    );
}

#[tokio::test]
async fn a_pause_is_never_lifted_automatically_and_scopes_nest() {
    let fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let dept = fx.add_department("Eng").await;
    let dep = fx.task("dep").await;
    let held = fx
        .svc
        .create_task(NewTask {
            dependencies: vec![dep.id],
            // An employee may only pause a task they manage.
            responsible_manager: Some(who),
            ..fx.new_task("held")
        })
        .await
        .unwrap();
    let in_dept = fx
        .svc
        .create_task(NewTask {
            department: Some(dept),
            ..fx.new_task("in dept")
        })
        .await
        .unwrap();

    // An individual hold, placed for its own reason.
    fx.svc
        .pause_tasks(
            PauseScope::Task(held.id),
            Actor::Employee(who),
            "needs a decision",
        )
        .await
        .unwrap();
    // Completing the dependency would normally promote it. Not while paused.
    fx.finish(dep.id, who).await;
    assert_eq!(fx.status(held.id).await, TaskStatus::Paused);
    assert!(
        fx.svc
            .refresh_readiness(fx.company)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(fx.status(held.id).await, TaskStatus::Paused);

    // Company-wide pause and resume: the narrower hold survives.
    let all = fx
        .svc
        .pause_tasks(PauseScope::Company(fx.company), Actor::Owner, "emergency")
        .await
        .unwrap();
    assert_eq!(all.already_paused, vec![held.id]);
    assert_eq!(all.paused.len(), 1);
    // A department resume lifts the company hold for its own tasks.
    let dept_resume = fx
        .svc
        .resume_tasks(PauseScope::Department(dept), Actor::Owner)
        .await
        .unwrap();
    assert_eq!(dept_resume.resumed.len(), 1);
    assert_eq!(fx.status(in_dept.id).await, TaskStatus::Backlog);
    let company_resume = fx
        .svc
        .resume_tasks(PauseScope::Company(fx.company), Actor::Owner)
        .await
        .unwrap();
    assert!(company_resume.resumed.is_empty());
    assert_eq!(company_resume.still_held, vec![held.id]);

    // Resuming the task itself lifts it, and the readiness rule catches up:
    // its dependency completed while it was held, so it lands on Ready.
    let own = fx
        .svc
        .resume_tasks(PauseScope::Task(held.id), Actor::Owner)
        .await
        .unwrap();
    assert_eq!(own.resumed[0].to, TaskStatus::Ready);
    assert_eq!(fx.status(held.id).await, TaskStatus::Ready);

    // A plain transition to Paused is a single-task hold; a paused task can
    // still be cancelled, which clears the hold.
    let p = fx
        .svc
        .transition(
            held.id,
            Transition::to(TaskStatus::Paused).with_reason("hold"),
        )
        .await
        .unwrap()
        .task;
    assert_eq!(p.pause.unwrap().scope, PauseScope::Task(held.id));
    let cancelled = fx.svc.cancel(held.id, "not needed").await.unwrap().task;
    assert_eq!(
        (cancelled.status, cancelled.pause),
        (TaskStatus::Cancelled, None)
    );

    // Pausing a task holds its open subtree; a lost owner means Ready on resume.
    let parent = fx.task("parent").await;
    let child = fx
        .svc
        .create_task(NewTask {
            parent: Some(parent.id),
            ..fx.new_task("child")
        })
        .await
        .unwrap();
    fx.start(child.id, who).await;
    let tree = fx
        .svc
        .pause_tasks(PauseScope::Task(parent.id), Actor::Owner, "")
        .await
        .unwrap();
    assert_eq!(tree.paused.len(), 2);
    fx.svc.unassign(child.id).await.unwrap();
    assert_eq!(fx.status(child.id).await, TaskStatus::Paused);
    fx.svc
        .resume_tasks(PauseScope::Task(parent.id), Actor::Owner)
        .await
        .unwrap();
    assert_eq!(fx.status(child.id).await, TaskStatus::Ready);
    // Unknown scopes are errors, not silent no-ops.
    assert!(matches!(
        fx.svc
            .pause_tasks(PauseScope::Task(TaskId::new()), Actor::Owner, "x")
            .await
            .unwrap_err(),
        TaskError::NotFound { .. }
    ));
    // Failed and finished work cannot be paused at all.
    let err = fx
        .svc
        .transition(dep.id, Transition::to(TaskStatus::Paused))
        .await
        .unwrap_err();
    assert!(matches!(err, TaskError::InvalidTransition { .. }));
}
