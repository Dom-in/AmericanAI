//! Status history.

use super::*;

#[tokio::test]
async fn every_status_change_is_recorded_with_its_actor_and_cause() {
    let mut fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let t = fx.task("t").await;
    let owner = fx.svc.acting_as(Actor::Owner);
    owner
        .transition(t.id, Transition::to(TaskStatus::Ready))
        .await
        .unwrap();
    fx.svc.assign(t.id, who).await.unwrap();
    let worker = fx.svc.acting_as(Actor::Employee(who));
    worker
        .transition(t.id, Transition::to(TaskStatus::InProgress))
        .await
        .unwrap();
    worker.complete(t.id, passing(0)).await.unwrap();

    let history = fx.svc.status_history(t.id).await.unwrap();
    let seen: Vec<(Option<TaskStatus>, TaskStatus, Actor, &str)> = history
        .iter()
        .map(|h| (h.from, h.to, h.actor, h.cause.as_str()))
        .collect();
    use TaskStatus::*;
    assert_eq!(
        seen,
        vec![
            (None, Backlog, Actor::System, "created"),
            (Some(Backlog), Ready, Actor::Owner, "transition"),
            (Some(Ready), Assigned, Actor::System, "assigned"),
            (
                Some(Assigned),
                InProgress,
                Actor::Employee(who),
                "transition"
            ),
            (
                Some(InProgress),
                Completed,
                Actor::Employee(who),
                "transition"
            ),
        ]
    );
    assert!(
        history
            .windows(2)
            .all(|w| w[0].seq < w[1].seq && w[0].at <= w[1].at)
    );

    // The same actor travels in every event payload.
    let events = fx.drain_kind(EventKind::TaskStatusChanged);
    assert_eq!(events.len(), 4);
    assert_eq!(
        events[0].payload["actor"],
        serde_json::json!({"kind": "owner"})
    );
    assert_eq!(
        events[1].payload["actor"],
        serde_json::json!({"kind": "system"})
    );
    assert_eq!(
        events[3].payload["actor"],
        serde_json::json!({"kind": "employee", "id": who})
    );
    // The handle the fixture holds is untouched by `acting_as`.
    assert_eq!(fx.svc.actor(), Actor::System);
    assert!(matches!(
        fx.svc.status_history(TaskId::new()).await.unwrap_err(),
        TaskError::NotFound { .. }
    ));
}

#[tokio::test]
async fn cascaded_side_effects_are_recorded_too() {
    let fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let dep = fx.task("dep").await;
    let waiting = fx.task_depending_on("waiting", &[dep.id]).await;
    let also = fx.task_depending_on("also waiting", &[dep.id]).await;

    // Completion promotes both dependents; the promotion is attributed to
    // the completing actor and labelled as a dependency change.
    fx.start(dep.id, who).await;
    fx.svc
        .acting_as(Actor::Employee(who))
        .complete(dep.id, passing(0))
        .await
        .unwrap();
    for id in [waiting.id, also.id] {
        let last = fx.svc.status_history(id).await.unwrap().pop().unwrap();
        assert_eq!(
            (last.from, last.to, last.cause.as_str(), last.actor),
            (
                Some(TaskStatus::Backlog),
                TaskStatus::Ready,
                "dependency_change",
                Actor::Employee(who)
            )
        );
    }

    // Failing blocks dependents; the failure category is recorded on the entry.
    let flaky = fx.task("flaky").await;
    let victim = fx.task_depending_on("victim", &[flaky.id]).await;
    fx.start(flaky.id, who).await;
    fx.svc
        .fail(
            flaky.id,
            FailureInfo {
                category: FailureCategory::Tool,
                message: "compiler crashed".into(),
            },
        )
        .await
        .unwrap();
    let failed = fx
        .svc
        .status_history(flaky.id)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(failed.failure_category, Some(FailureCategory::Tool));
    assert_eq!(failed.reason.as_deref(), Some("compiler crashed"));
    let blocked = fx
        .svc
        .status_history(victim.id)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(
        (blocked.to, blocked.cause.as_str()),
        (TaskStatus::Blocked, "dependency_change")
    );
    assert!(blocked.reason.unwrap().contains("\"flaky\" (failed)"));

    // Cancelling a parent cancels its subtree, one entry per descendant.
    let parent = fx.task("parent").await;
    let child = fx
        .svc
        .create_task(NewTask {
            parent: Some(parent.id),
            ..fx.new_task("child")
        })
        .await
        .unwrap();
    fx.svc
        .acting_as(Actor::Owner)
        .cancel(parent.id, "scope cut")
        .await
        .unwrap();
    let cancelled = fx
        .svc
        .status_history(child.id)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(
        (cancelled.to, cancelled.cause.as_str(), cancelled.actor),
        (TaskStatus::Cancelled, "parent_cancelled", Actor::Owner)
    );

    // A stale status healed by the refresh leaves a trace as well.
    let a = fx.task("a").await;
    let b = fx.task_depending_on("b", &[a.id]).await;
    fx.force_status(b.id, TaskStatus::Ready).await;
    let before = fx.svc.status_history(b.id).await.unwrap().len();
    fx.svc.refresh_readiness(fx.company).await.unwrap();
    let after = fx.svc.status_history(b.id).await.unwrap();
    assert_eq!(after.len(), before + 1);
    assert_eq!(after.last().unwrap().cause, "readiness_refresh");
}
