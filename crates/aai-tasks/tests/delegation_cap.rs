//! Runaway protection for delegation: a task passed on too many times goes
//! to the owner instead of round the team again.

mod common;

use aai_core::EventKind;
use aai_core::id::EmployeeId;
use aai_tasks::{Actor, DEFAULT_MAX_REDELEGATIONS, TaskError, TaskService, TaskStatus};
use common::Fx;

struct Team {
    fx: Fx,
    people: Vec<EmployeeId>,
    /// Acts as the system, like the worker loop and the planner.
    system: TaskService,
}

async fn team(n: usize) -> Team {
    let fx = Fx::new().await;
    let mut people = vec![];
    for i in 0..n {
        people.push(fx.add_employee(&format!("E{i}")).await);
    }
    let system = fx.svc.acting_as(Actor::System);
    Team { fx, people, system }
}

fn capped(r: Result<aai_tasks::Task, TaskError>) -> (u32, u32) {
    match r {
        Err(TaskError::DelegationCapped {
            redelegations, cap, ..
        }) => (redelegations, cap),
        other => panic!("expected DelegationCapped, got {other:?}"),
    }
}

#[tokio::test]
async fn the_default_cap_hands_the_task_to_the_owner() {
    let mut t = team(6).await;
    let task = t.fx.task("Ping-pong").await;
    t.fx.go(task.id, TaskStatus::Ready).await;
    // The first assignment is not a re-delegation; the next three are.
    for (i, who) in t.people.iter().take(4).enumerate() {
        t.system.assign(task.id, *who).await.unwrap();
        assert_eq!(t.system.redelegations(task.id).await.unwrap(), i as u32);
    }
    assert_eq!(DEFAULT_MAX_REDELEGATIONS, 3);
    t.fx.drain();

    let (redelegations, cap) = capped(t.system.assign(task.id, t.people[4]).await);
    assert_eq!((redelegations, cap), (3, 3));
    let now = t.fx.svc.get_task(task.id).await.unwrap();
    assert_eq!(now.assignee, Some(t.people[3]), "not passed on");
    assert_eq!(now.status, TaskStatus::Blocked);
    let reason = now.status_reason.unwrap().message;
    assert!(reason.contains("handed to the owner"), "{reason}");

    let events = t.fx.drain_kind(EventKind::TaskDelegationCapped);
    assert_eq!(events.len(), 1);
    let p = &events[0].payload;
    assert_eq!(p["task_id"], serde_json::json!(task.id));
    assert_eq!(p["cap"], 3);
    assert_eq!(p["needs"], "owner");
    assert_eq!(p["attempted_assignee_id"], serde_json::json!(t.people[4]));
}

#[tokio::test]
async fn giving_it_back_to_the_same_person_is_not_passing_it_on() {
    let t = team(2).await;
    let task = t.fx.task("Same hands").await;
    t.fx.go(task.id, TaskStatus::Ready).await;
    t.system.assign(task.id, t.people[0]).await.unwrap();
    for _ in 0..10 {
        t.system.unassign(task.id).await.unwrap();
        t.system.assign(task.id, t.people[0]).await.unwrap();
    }
    assert_eq!(t.system.redelegations(task.id).await.unwrap(), 0);
}

#[tokio::test]
async fn unassigning_first_does_not_dodge_the_count() {
    let t = team(3).await;
    let task = t.fx.task("Sneaky").await;
    t.fx.go(task.id, TaskStatus::Ready).await;
    t.system.assign(task.id, t.people[0]).await.unwrap();
    t.system.unassign(task.id).await.unwrap();
    t.system.assign(task.id, t.people[1]).await.unwrap();
    assert_eq!(t.system.redelegations(task.id).await.unwrap(), 1);
}

#[tokio::test]
async fn the_cap_is_per_company_and_only_the_owner_sets_it() {
    let t = team(4).await;
    let company = t.fx.company;
    assert_eq!(t.system.delegation_cap(company).await.unwrap(), 3);
    assert!(matches!(
        t.system.set_delegation_cap(company, Some(9)).await,
        Err(TaskError::NotAuthorised(_))
    ));
    let worker = t.fx.svc.acting_as(Actor::Employee(t.people[0]));
    assert!(matches!(
        worker.set_delegation_cap(company, Some(9)).await,
        Err(TaskError::NotAuthorised(_))
    ));
    let owner = t.fx.svc.acting_as(Actor::Owner);
    assert!(matches!(
        owner.set_delegation_cap(company, Some(1_000)).await,
        Err(TaskError::Invalid(_))
    ));
    assert_eq!(owner.set_delegation_cap(company, Some(1)).await.unwrap(), 1);
    assert_eq!(t.system.delegation_cap(company).await.unwrap(), 1);

    let other = t.fx.add_company("Other").await;
    assert_eq!(t.system.delegation_cap(other).await.unwrap(), 3);

    let task = t.fx.task("Tight").await;
    t.fx.go(task.id, TaskStatus::Ready).await;
    t.system.assign(task.id, t.people[0]).await.unwrap();
    t.system.assign(task.id, t.people[1]).await.unwrap();
    assert_eq!(capped(t.system.assign(task.id, t.people[2]).await), (1, 1));

    // Back to the default.
    assert_eq!(owner.set_delegation_cap(company, None).await.unwrap(), 3);
    assert_eq!(t.system.delegation_cap(company).await.unwrap(), 3);
}

#[tokio::test]
async fn a_zero_cap_allows_the_first_assignment_only() {
    let t = team(2).await;
    let owner = t.fx.svc.acting_as(Actor::Owner);
    owner
        .set_delegation_cap(t.fx.company, Some(0))
        .await
        .unwrap();
    let task = t.fx.task("Once").await;
    t.fx.go(task.id, TaskStatus::Ready).await;
    t.system.assign(task.id, t.people[0]).await.unwrap();
    assert_eq!(capped(t.system.assign(task.id, t.people[1]).await), (0, 0));
}

#[tokio::test]
async fn the_owner_is_never_capped_and_resets_the_count() {
    let t = team(6).await;
    let owner = t.fx.svc.acting_as(Actor::Owner);
    owner
        .set_delegation_cap(t.fx.company, Some(1))
        .await
        .unwrap();
    let task = t.fx.task("Owner decides").await;
    t.fx.go(task.id, TaskStatus::Ready).await;
    for who in &t.people {
        owner.assign(task.id, *who).await.unwrap();
    }
    assert_eq!(owner.redelegations(task.id).await.unwrap(), 0);
    // After the owner's decision the team gets the full cap again.
    t.system.assign(task.id, t.people[0]).await.unwrap();
    assert_eq!(t.system.redelegations(task.id).await.unwrap(), 1);
    assert!(t.system.assign(task.id, t.people[1]).await.is_err());
    // The owner takes the blocked task and gives it to someone.
    let done = owner.assign(task.id, t.people[2]).await.unwrap();
    assert_eq!(done.assignee, Some(t.people[2]));
}
