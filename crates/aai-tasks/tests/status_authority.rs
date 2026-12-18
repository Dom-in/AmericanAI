//! Who may change a task's status: the assignee moves their own work along,
//! the responsible manager (when not also the assignee) makes the manager
//! decisions, nobody else in the company may, and the owner and the system
//! always may.

mod common;

use aai_core::id::{EmployeeId, TaskId};
use aai_tasks::{
    Actor, ColumnKey, NewTask, PauseScope, Task, TaskError, TaskPatch, TaskResult, TaskSpec,
    TaskStatus, Transition,
};
use common::{Fx, evidence};

fn denied<T: std::fmt::Debug>(r: Result<T, TaskError>) -> bool {
    matches!(r, Err(TaskError::NotAuthorised(_)))
}

struct Team {
    fx: Fx,
    worker: EmployeeId,
    manager: EmployeeId,
    outsider: EmployeeId,
    task: Task,
}

/// A task with one criterion, managed by `manager`, Assigned to `worker`.
async fn team() -> Team {
    let fx = Fx::new().await;
    let worker = fx.add_employee("Ada").await;
    let manager = fx.add_employee("Max").await;
    let outsider = fx.add_employee("Eve").await;
    let mut new = fx.new_task("t");
    new.spec = TaskSpec {
        acceptance_criteria: vec!["works".into()],
        ..Default::default()
    };
    new.responsible_manager = Some(manager);
    let t = fx.svc.create_task(new).await.unwrap();
    fx.go(t.id, TaskStatus::Ready).await;
    let task = fx.svc.assign(t.id, worker).await.unwrap();
    assert_eq!(task.status, TaskStatus::Assigned);
    Team {
        fx,
        worker,
        manager,
        outsider,
        task,
    }
}

fn to(status: TaskStatus) -> Transition {
    Transition::to(status)
}

#[tokio::test]
async fn an_employee_moves_only_tasks_assigned_to_them_or_that_they_manage() {
    let t = team().await;
    let id = t.task.id;
    let eve = t.fx.svc.acting_as(Actor::Employee(t.outsider));
    for status in [
        TaskStatus::InProgress,
        TaskStatus::Blocked,
        TaskStatus::Failed,
        TaskStatus::Cancelled,
        TaskStatus::Ready,
        TaskStatus::Paused,
    ] {
        assert!(denied(eve.transition(id, to(status)).await), "{status}");
    }
    assert!(denied(eve.cancel(id, "mine now").await));
    assert!(denied(
        eve.move_task(
            id,
            ColumnKey::Core(TaskStatus::Cancelled),
            Actor::Employee(t.outsider)
        )
        .await
    ));
    assert!(denied(
        eve.move_task(
            id,
            ColumnKey::Phase("hacking".into()),
            Actor::Employee(t.outsider)
        )
        .await
    ));
    let stored = t.fx.svc.get_task(id).await.unwrap();
    assert_eq!(stored.status, TaskStatus::Assigned);
    assert_eq!(stored.assignee, Some(t.worker));
    assert_eq!(t.fx.svc.status_history(id).await.unwrap().len(), 3);
}

#[tokio::test]
async fn the_assignee_does_the_work_but_not_the_manager_decisions() {
    let t = team().await;
    let id = t.task.id;
    let ada = t.fx.svc.acting_as(Actor::Employee(t.worker));

    // Start, block, resume, submit for testing and review.
    ada.transition(id, to(TaskStatus::InProgress))
        .await
        .unwrap();
    ada.transition(id, to(TaskStatus::Blocked).with_reason("waiting for keys"))
        .await
        .unwrap();
    ada.transition(id, to(TaskStatus::InProgress))
        .await
        .unwrap();
    ada.transition(id, to(TaskStatus::Testing)).await.unwrap();
    ada.transition(id, to(TaskStatus::Reviewing)).await.unwrap();

    // The review is the manager's: the worker can neither accept nor pull it back.
    let max = t.fx.svc.acting_as(Actor::Employee(t.manager));
    max.record_result(
        id,
        TaskResult {
            evidence: vec![evidence(Some(0), true)],
            ..Default::default()
        },
    )
    .await
    .unwrap();
    for status in [
        TaskStatus::Completed,
        TaskStatus::InProgress,
        TaskStatus::Testing,
        TaskStatus::Cancelled,
        TaskStatus::Paused,
    ] {
        assert!(denied(ada.transition(id, to(status)).await), "{status}");
    }
    assert!(denied(
        ada.move_task(
            id,
            ColumnKey::Core(TaskStatus::Completed),
            Actor::Employee(t.worker)
        )
        .await
    ));
    assert!(denied(
        ada.pause_tasks(PauseScope::Task(id), Actor::Employee(t.worker), "break")
            .await
    ));
    assert_eq!(t.fx.status(id).await, TaskStatus::Reviewing);

    // Nor reassign it, nor rewrite its acceptance criteria.
    assert!(denied(ada.assign(id, t.outsider).await));
    assert!(denied(ada.unassign(id).await));
    assert!(denied(
        ada.update_task(
            id,
            TaskPatch {
                spec: Some(TaskSpec::default()),
                ..Default::default()
            }
        )
        .await
    ));
    // Descriptive edits stay possible.
    ada.update_task(
        id,
        TaskPatch {
            description: Some("with notes".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();

    // The manager accepts.
    max.transition(id, to(TaskStatus::Completed)).await.unwrap();
    assert_eq!(t.fx.status(id).await, TaskStatus::Completed);
}

#[tokio::test]
async fn the_manager_reviews_reassigns_and_holds_but_does_not_start_the_work() {
    let t = team().await;
    let id = t.task.id;
    let max = t.fx.svc.acting_as(Actor::Employee(t.manager));
    let ada = t.fx.svc.acting_as(Actor::Employee(t.worker));

    // Starting the work is the assignee's.
    assert!(denied(max.transition(id, to(TaskStatus::InProgress)).await));
    ada.transition(id, to(TaskStatus::InProgress))
        .await
        .unwrap();
    ada.transition(id, to(TaskStatus::Reviewing)).await.unwrap();

    // Reject the review back to work, pause and resume, reassign.
    max.transition(id, to(TaskStatus::InProgress).with_reason("needs tests"))
        .await
        .unwrap();
    let paused = max
        .pause_tasks(PauseScope::Task(id), Actor::Employee(t.manager), "hold on")
        .await
        .unwrap();
    assert_eq!(paused.paused.len(), 1);
    // The worker cannot lift the manager's hold.
    assert!(denied(
        ada.resume_tasks(PauseScope::Task(id), Actor::Employee(t.worker))
            .await
    ));
    assert_eq!(t.fx.status(id).await, TaskStatus::Paused);
    max.resume_tasks(PauseScope::Task(id), Actor::Employee(t.manager))
        .await
        .unwrap();
    assert_eq!(t.fx.status(id).await, TaskStatus::InProgress);
    let reassigned = max.assign(id, t.outsider).await.unwrap();
    assert_eq!(reassigned.assignee, Some(t.outsider));
    // The previous assignee lost their say.
    assert!(denied(ada.transition(id, to(TaskStatus::Blocked)).await));

    // Wider holds are not an employee's to place.
    let company = t.fx.svc.get_task(id).await.unwrap().company;
    assert!(denied(
        max.pause_tasks(
            PauseScope::Company(company),
            Actor::Employee(t.manager),
            "all stop"
        )
        .await
    ));
    assert_eq!(t.fx.status(id).await, TaskStatus::InProgress);

    // The manager cannot hand the reviewing role to someone else either.
    assert!(denied(
        max.update_task(
            id,
            TaskPatch {
                responsible_manager: Some(Some(t.worker)),
                ..Default::default()
            }
        )
        .await
    ));
}

#[tokio::test]
async fn a_manager_who_is_also_the_assignee_is_only_the_worker() {
    let t = team().await;
    let id = t.task.id;
    t.fx.svc.assign(id, t.manager).await.unwrap();
    let max = t.fx.svc.acting_as(Actor::Employee(t.manager));
    max.transition(id, to(TaskStatus::InProgress))
        .await
        .unwrap();
    max.transition(id, to(TaskStatus::Reviewing)).await.unwrap();
    t.fx.svc
        .record_result(
            id,
            TaskResult {
                evidence: vec![evidence(Some(0), true)],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(denied(max.transition(id, to(TaskStatus::Completed)).await));
    assert!(denied(max.cancel(id, "done with it").await));
    assert!(denied(max.assign(id, t.worker).await));
    // The owner decides instead.
    t.fx.svc
        .acting_as(Actor::Owner)
        .transition(id, to(TaskStatus::Completed))
        .await
        .unwrap();
}

#[tokio::test]
async fn claims_are_made_by_the_worker_themselves() {
    let fx = Fx::new().await;
    let ada = fx.add_employee("Ada").await;
    let bob = fx.add_employee("Bob").await;
    let first = fx.task("first").await;
    let second = fx.task("second").await;
    for t in [first.id, second.id] {
        fx.go(t, TaskStatus::Ready).await;
    }
    let as_ada = fx.svc.acting_as(Actor::Employee(ada));
    // Not on someone else's behalf...
    assert!(denied(as_ada.claim(first.id, bob).await));
    assert_eq!(fx.status(first.id).await, TaskStatus::Ready);
    // ...but for themselves, from the pool, and as the scheduler does it.
    let claim = as_ada.claim(first.id, ada).await.unwrap();
    assert_eq!(claim.task.assignee, Some(ada));
    assert_eq!(claim.task.status, TaskStatus::InProgress);
    let claim = fx.svc.claim(second.id, bob).await.unwrap();
    assert_eq!(claim.task.assignee, Some(bob));
}

#[tokio::test]
async fn employees_cannot_make_themselves_the_reviewer() {
    let t = team().await;
    let eve = t.fx.svc.acting_as(Actor::Employee(t.outsider));
    assert!(denied(
        eve.update_task(
            t.task.id,
            TaskPatch {
                responsible_manager: Some(Some(t.outsider)),
                ..Default::default()
            }
        )
        .await
    ));
    let mut own = NewTask::new(t.fx.company, "self-reviewed");
    own.responsible_manager = Some(t.outsider);
    assert!(denied(eve.create_task(own).await));
    // Naming someone else (as the toolkit does with the proposer's manager) is fine.
    let mut proposal = NewTask::new(t.fx.company, "proposal");
    proposal.responsible_manager = Some(t.manager);
    eve.create_task(proposal).await.unwrap();
    assert_eq!(
        t.fx.svc
            .get_task(t.task.id)
            .await
            .unwrap()
            .responsible_manager,
        Some(t.manager)
    );
}

#[tokio::test]
async fn owner_and_system_keep_every_transition() {
    let t = team().await;
    let id: TaskId = t.task.id;
    let owner = t.fx.svc.acting_as(Actor::Owner);
    owner
        .transition(id, to(TaskStatus::InProgress))
        .await
        .unwrap();
    t.fx.svc
        .transition(id, to(TaskStatus::Reviewing))
        .await
        .unwrap();
    owner
        .transition(id, to(TaskStatus::InProgress))
        .await
        .unwrap();
    t.fx.svc.cancel(id, "no longer needed").await.unwrap();
    assert_eq!(t.fx.status(id).await, TaskStatus::Cancelled);
}
