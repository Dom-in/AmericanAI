//! "Done" waits for the merge: the pull-request gate on completion, the
//! owner's switch per project, and finishing accepted work after the merge.
//! The pull requests are `git_trace` rows, as aai-git writes them.

mod common;

use aai_core::id::{EmployeeId, ProjectId, TaskId};
use aai_tasks::{
    Actor, ColumnKey, MergeCompletion, MergeFollowUp, MoveOutcome, MoveRefusalKind, NewProject,
    TaskError, TaskResult, TaskStatus, Transition,
};
use common::{Fx, passing};

const NOW: &str = "2026-01-01T00:00:00Z";

async fn pr(fx: &Fx, task: TaskId, number: i64, state: &str) {
    sqlx::query(
        "INSERT OR IGNORE INTO git_repositories (id, owner, name, default_branch, pr_mode, merge_strategy, policy, templates, created_at, updated_at)
         VALUES ('r1', 'acme', 'widgets', 'main', 'auto_pr', 'squash', '{}', '{}', ?1, ?1)",
    )
    .bind(NOW)
    .execute(fx.db.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO git_trace (id, repository_id, task_id, branch, pr_number, pr_state, created_at, updated_at)
         VALUES (?1, 'r1', ?2, ?1, ?3, ?4, ?5, ?5)",
    )
    .bind(format!("t{number}"))
    .bind(task.to_string())
    .bind(number)
    .bind(state)
    .bind(NOW)
    .execute(fx.db.pool())
    .await
    .unwrap();
}

async fn set_state(fx: &Fx, number: i64, state: &str) {
    sqlx::query("UPDATE git_trace SET pr_state=? WHERE pr_number=?")
        .bind(state)
        .bind(number)
        .execute(fx.db.pool())
        .await
        .unwrap();
}

/// A task in review, worked on by `who`, with one criterion.
async fn in_review(fx: &Fx, who: EmployeeId, project: Option<ProjectId>) -> TaskId {
    let mut new = fx.new_task("Fix the crash");
    new.project = project;
    new.spec.acceptance_criteria = vec!["it works".into()];
    let id = fx.svc.create_task(new).await.unwrap().id;
    fx.start(id, who).await;
    fx.go(id, TaskStatus::Reviewing).await;
    id
}

#[tokio::test]
async fn nobody_completes_a_task_before_its_pull_request_is_merged() {
    let fx = Fx::new().await;
    let ada = fx.add_employee("Ada").await;
    let id = in_review(&fx, ada, None).await;
    pr(&fx, id, 7, "open").await;
    for actor in [Actor::Owner, Actor::System] {
        let err = fx
            .svc
            .acting_as(actor)
            .complete(id, passing(1))
            .await
            .unwrap_err();
        assert!(
            matches!(&err, TaskError::PullRequestNotMerged { pull_requests, .. } if pull_requests[0].number == 7),
            "{err}"
        );
        assert!(err.to_string().contains("acme/widgets #7 (open)"), "{err}");
    }
    assert_eq!(fx.status(id).await, TaskStatus::Reviewing);

    // The board says why, instead of failing.
    fx.svc.record_result(id, passing(1)).await.unwrap();
    let moved = fx
        .svc
        .move_task(id, ColumnKey::Core(TaskStatus::Completed), Actor::Owner)
        .await
        .unwrap();
    let MoveOutcome::Refused(refusal) = moved else {
        panic!("{moved:?}")
    };
    assert_eq!(refusal.kind, MoveRefusalKind::PullRequestNotMerged);

    set_state(&fx, 7, "merged").await;
    fx.svc.complete(id, passing(1)).await.unwrap();
    assert_eq!(fx.status(id).await, TaskStatus::Completed);
}

#[tokio::test]
async fn a_task_without_a_pull_request_completes_as_before() {
    let fx = Fx::new().await;
    let ada = fx.add_employee("Ada").await;
    let id = in_review(&fx, ada, None).await;
    let done = fx
        .svc
        .complete_or_await_merge(id, passing(1))
        .await
        .unwrap();
    assert!(matches!(done, MergeCompletion::Done(_)), "{done:?}");
    assert!(fx.svc.merge_follow_ups().await.unwrap().is_empty());
}

#[tokio::test]
async fn accepted_work_is_done_when_the_merge_is_on_record() {
    let fx = Fx::new().await;
    let ada = fx.add_employee("Ada").await;
    let id = in_review(&fx, ada, None).await;
    pr(&fx, id, 7, "open").await;
    let next = fx.task_depending_on("Announce it", &[id]).await;
    let owner = fx.svc.acting_as(Actor::Owner);

    // Other gates are not skipped by waiting.
    let err = owner
        .complete_or_await_merge(id, TaskResult::default())
        .await
        .unwrap_err();
    assert!(matches!(err, TaskError::UnverifiedCriteria { .. }), "{err}");
    assert!(fx.svc.merge_waits(None).await.unwrap().is_empty());

    let waiting = owner.complete_or_await_merge(id, passing(1)).await.unwrap();
    let MergeCompletion::AwaitingMerge { task, .. } = waiting else {
        panic!("{waiting:?}")
    };
    assert_eq!(task.status, TaskStatus::Reviewing);
    assert_eq!(
        fx.svc.get_task(id).await.unwrap().result,
        Some(passing(1)),
        "the verdict is kept"
    );
    let waits = fx.svc.merge_waits(Some(fx.company)).await.unwrap();
    assert_eq!((waits.len(), waits[0].accepted_by), (1, Actor::Owner));
    let other = fx.add_company("Other").await;
    assert!(fx.svc.merge_waits(Some(other)).await.unwrap().is_empty());

    assert_eq!(
        fx.svc.follow_up_merge(id).await.unwrap(),
        MergeFollowUp::StillWaiting
    );
    assert_ne!(fx.status(next.id).await, TaskStatus::Ready);
    set_state(&fx, 7, "merged").await;
    let done = fx.svc.follow_up_merge(id).await.unwrap();
    assert!(
        matches!(&done, MergeFollowUp::Completed { accepted_by: Actor::Owner, outcome } if outcome.task.status == TaskStatus::Completed),
        "{done:?}"
    );
    assert_eq!(fx.status(next.id).await, TaskStatus::Ready);
    assert_eq!(
        fx.svc.follow_up_merge(id).await.unwrap(),
        MergeFollowUp::NotWaiting
    );
}

#[tokio::test]
async fn an_acceptance_does_not_outlive_its_review() {
    let fx = Fx::new().await;
    let ada = fx.add_employee("Ada").await;
    let id = in_review(&fx, ada, None).await;
    pr(&fx, id, 7, "open").await;
    let owner = fx.svc.acting_as(Actor::Owner);
    owner.complete_or_await_merge(id, passing(1)).await.unwrap();
    // Sent back and handed in again: other work than the owner accepted.
    fx.go(id, TaskStatus::InProgress).await;
    fx.go(id, TaskStatus::Reviewing).await;
    assert!(fx.svc.merge_waits(None).await.unwrap().is_empty());
    set_state(&fx, 7, "merged").await;
    assert_eq!(
        fx.svc.follow_up_merge(id).await.unwrap(),
        MergeFollowUp::NotWaiting
    );
    assert_eq!(fx.status(id).await, TaskStatus::Reviewing);
}

#[tokio::test]
async fn closed_without_merging_goes_back_to_the_owner() {
    let fx = Fx::new().await;
    let ada = fx.add_employee("Ada").await;
    let id = in_review(&fx, ada, None).await;
    pr(&fx, id, 7, "open").await;
    let owner = fx.svc.acting_as(Actor::Owner);
    owner.complete_or_await_merge(id, passing(1)).await.unwrap();
    set_state(&fx, 7, "closed").await;
    let back = fx.svc.follow_up_merge(id).await.unwrap();
    assert!(
        matches!(&back, MergeFollowUp::BackToReview { reason, .. } if reason.contains("closed without merging")),
        "{back:?}"
    );
    assert!(fx.svc.merge_waits(None).await.unwrap().is_empty());
    // There is no merge to wait for, so accepting it again is refused.
    let err = owner
        .complete_or_await_merge(id, passing(1))
        .await
        .unwrap_err();
    assert!(
        matches!(err, TaskError::PullRequestNotMerged { .. }),
        "{err}"
    );
    // A replacement that was merged settles it.
    pr(&fx, id, 8, "merged").await;
    owner.complete(id, passing(1)).await.unwrap();
}

#[tokio::test]
async fn only_the_owner_switches_the_rule_off_and_only_for_that_project() {
    let fx = Fx::new().await;
    let ada = fx.add_employee("Ada").await;
    let project = |name: &str| fx.svc.create_project(NewProject::new(fx.company, name));
    let (a, b) = (
        project("A").await.unwrap().id,
        project("B").await.unwrap().id,
    );
    assert!(
        fx.svc.project_requires_merge(a).await.unwrap(),
        "on by default"
    );
    for actor in [Actor::Employee(ada), Actor::System] {
        let err = fx
            .svc
            .acting_as(actor)
            .set_project_requires_merge(a, false)
            .await
            .unwrap_err();
        assert!(matches!(err, TaskError::NotAuthorised(_)), "{err}");
    }
    let in_a = in_review(&fx, ada, Some(a)).await;
    let in_b = in_review(&fx, ada, Some(b)).await;
    pr(&fx, in_a, 1, "open").await;
    pr(&fx, in_b, 2, "open").await;
    let owner = fx.svc.acting_as(Actor::Owner);
    owner
        .complete_or_await_merge(in_a, passing(1))
        .await
        .unwrap();
    owner.set_project_requires_merge(a, false).await.unwrap();
    // Accepted work that was waiting is finished.
    let done = fx.svc.follow_up_merge(in_a).await.unwrap();
    assert!(matches!(done, MergeFollowUp::Completed { .. }), "{done:?}");
    let err = fx
        .svc
        .transition(
            in_b,
            Transition::to(TaskStatus::Completed).with_result(passing(1)),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(err, TaskError::PullRequestNotMerged { .. }),
        "{err}"
    );
    owner.set_project_requires_merge(a, true).await.unwrap();
    assert!(fx.svc.project_requires_merge(a).await.unwrap());
}
