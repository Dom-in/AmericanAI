//! Failing, cancelling and releasing work, and readiness repair.

use super::*;

#[tokio::test]
async fn failing_blocks_direct_dependents_and_retrying_releases_them() {
    let mut fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let root = fx.task("migrate schema").await;
    let direct = fx.task_depending_on("update api", &[root.id]).await;
    let indirect = fx.task_depending_on("update ui", &[direct.id]).await;
    fx.start(root.id, who).await;
    fx.drain();

    let failure = FailureInfo {
        category: FailureCategory::Environment,
        message: "database unreachable".into(),
    };
    let outcome = fx.svc.fail(root.id, failure.clone()).await.unwrap();
    assert_eq!(outcome.task.status, TaskStatus::Failed);
    assert_eq!(outcome.task.result.as_ref().unwrap().failure, Some(failure));
    assert_eq!(outcome.affected(TaskStatus::Blocked), vec![direct.id]);

    let blocked = fx.svc.get_task(direct.id).await.unwrap();
    let reason = blocked.status_reason.unwrap();
    assert_eq!(reason.source, ReasonSource::Dependency);
    assert!(
        reason.message.contains("\"migrate schema\" (failed)"),
        "{}",
        reason.message
    );
    assert_eq!(
        fx.status(indirect.id).await,
        TaskStatus::Backlog,
        "only direct dependents are marked"
    );
    let events = fx.drain_kind(EventKind::TaskStatusChanged);
    assert_eq!(events.len(), 2);
    assert!(
        events[1].summary.contains("blocked by a dependency"),
        "{}",
        events[1].summary
    );

    // A blocked task cannot be forced to start.
    let err = fx
        .svc
        .transition(direct.id, Transition::to(TaskStatus::Ready))
        .await
        .unwrap_err();
    assert!(matches!(err, TaskError::DependenciesIncomplete { .. }));

    // Retry: the failed task goes back in play (still owned, so Assigned) and its dependent is released.
    let outcome = fx.svc.retry(root.id).await.unwrap();
    assert_eq!(outcome.task.status, TaskStatus::Assigned);
    assert_eq!(
        outcome.task.result.as_ref().unwrap().failure,
        None,
        "a retry starts clean"
    );
    assert_eq!(outcome.affected(TaskStatus::Planned), vec![direct.id]);

    fx.go(root.id, TaskStatus::InProgress).await;
    let outcome = fx
        .svc
        .complete(root.id, TaskResult::default())
        .await
        .unwrap();
    assert_eq!(outcome.affected(TaskStatus::Ready), vec![direct.id]);
}

#[tokio::test]
async fn failing_requires_a_description() {
    let fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let t = fx.task("t").await;
    fx.start(t.id, who).await;
    let err = fx
        .svc
        .transition(t.id, Transition::to(TaskStatus::Failed))
        .await
        .unwrap_err();
    assert!(matches!(err, TaskError::Invalid(_)), "{err}");
    let failed = fx
        .svc
        .transition(
            t.id,
            Transition::to(TaskStatus::Failed).with_reason("model looped"),
        )
        .await
        .unwrap()
        .task;
    let failure = failed.result.unwrap().failure.unwrap();
    assert_eq!(
        (failure.category, failure.message.as_str()),
        (FailureCategory::Unknown, "model looped")
    );
}

#[tokio::test]
async fn cancelling_blocks_dependents_until_the_dependency_is_removed() {
    let fx = Fx::new().await;
    let dep = fx.task("dep").await;
    let t = fx.task_depending_on("t", &[dep.id]).await;
    let outcome = fx.svc.cancel(dep.id, "descoped").await.unwrap();
    assert_eq!(outcome.affected(TaskStatus::Blocked), vec![t.id]);
    assert_eq!(outcome.task.status_reason.unwrap().message, "descoped");

    let t = fx.svc.remove_dependency(t.id, dep.id).await.unwrap();
    assert_eq!(t.status, TaskStatus::Ready, "nothing blocks it any more");
    assert_eq!(t.status_reason, None);
    assert!(matches!(
        fx.svc.remove_dependency(t.id, dep.id).await.unwrap_err(),
        TaskError::NotFound { .. }
    ));
}

#[tokio::test]
async fn releasing_and_unassigning_return_work_to_the_pool() {
    let mut fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let other = fx.add_employee("Grace").await;
    let t = fx.task("t").await;
    fx.go(t.id, TaskStatus::Ready).await;
    fx.drain();

    let t = fx.svc.assign(t.id, who).await.unwrap();
    assert_eq!((t.status, t.assignee), (TaskStatus::Assigned, Some(who)));
    let events = fx.drain();
    assert_eq!(
        events.iter().map(|e| e.kind).collect::<Vec<_>>(),
        vec![EventKind::TaskAssigned, EventKind::TaskStatusChanged]
    );
    assert_eq!(events[0].payload["assignee_id"], serde_json::json!(who));

    // Assigning the same person again is a no-op; reassigning keeps the status.
    fx.svc.assign(t.id, who).await.unwrap();
    assert!(fx.drain().is_empty());
    let t = fx.svc.assign(t.id, other).await.unwrap();
    assert_eq!((t.status, t.assignee), (TaskStatus::Assigned, Some(other)));
    assert_eq!(
        fx.drain()[0].payload["previous_assignee_id"],
        serde_json::json!(who)
    );

    // Explicitly moving in-flight work to Ready releases it.
    fx.go(t.id, TaskStatus::InProgress).await;
    let t = fx.go(t.id, TaskStatus::Ready).await;
    assert_eq!((t.status, t.assignee), (TaskStatus::Ready, None));

    // Unassign does the same.
    fx.svc.assign(t.id, who).await.unwrap();
    let t = fx.svc.unassign(t.id).await.unwrap();
    assert_eq!((t.status, t.assignee), (TaskStatus::Ready, None));
    assert_eq!(fx.svc.unassign(t.id).await.unwrap().assignee, None);
}

#[tokio::test]
async fn refresh_readiness_heals_stale_state_and_is_idempotent() {
    let fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let done = fx.task("done").await;
    let failed = fx.task("failed").await;
    let pending = fx.task("pending").await;
    let should_be_ready = fx.task_depending_on("should be ready", &[done.id]).await;
    let should_be_blocked = fx
        .task_depending_on("should be blocked", &[failed.id])
        .await;
    let should_be_planned = fx
        .task_depending_on("should be planned", &[pending.id])
        .await;
    let untouched_backlog = fx.task("no deps, backlog").await;
    let in_flight = fx.task("in flight").await;
    fx.start(in_flight.id, who).await;

    // Simulate a crash that lost every knock-on effect.
    fx.finish(done.id, who).await;
    fx.start(failed.id, who).await;
    fx.svc
        .transition(
            failed.id,
            Transition::to(TaskStatus::Failed).with_reason("boom"),
        )
        .await
        .unwrap();
    fx.force_status(should_be_ready.id, TaskStatus::Backlog)
        .await;
    fx.force_status(should_be_blocked.id, TaskStatus::Planned)
        .await;
    fx.force_status(should_be_planned.id, TaskStatus::Ready)
        .await;

    let changes = fx.svc.refresh_readiness(fx.company).await.unwrap();
    let mut changed: Vec<(TaskId, TaskStatus)> = changes.iter().map(|c| (c.task, c.to)).collect();
    changed.sort();
    assert_eq!(
        changed,
        vec![
            (should_be_ready.id, TaskStatus::Ready),
            (should_be_blocked.id, TaskStatus::Blocked),
            (should_be_planned.id, TaskStatus::Planned),
        ]
    );
    assert_eq!(
        fx.status(untouched_backlog.id).await,
        TaskStatus::Backlog,
        "untriaged work is not auto-promoted"
    );
    assert_eq!(fx.status(in_flight.id).await, TaskStatus::InProgress);

    assert!(
        fx.svc
            .refresh_readiness(fx.company)
            .await
            .unwrap()
            .is_empty(),
        "second run must change nothing"
    );
}
