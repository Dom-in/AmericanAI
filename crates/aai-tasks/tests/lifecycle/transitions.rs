//! The transition table, dependencies and dependent promotion.

use super::*;

#[tokio::test]
async fn transitions_outside_the_table_are_rejected() {
    let fx = Fx::new().await;
    let t = fx.task("t").await;
    let err = fx
        .svc
        .transition(t.id, Transition::to(TaskStatus::Completed))
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            TaskError::InvalidTransition {
                from: TaskStatus::Backlog,
                to: TaskStatus::Completed
            }
        ),
        "{err}"
    );
    let err = fx
        .svc
        .transition(t.id, Transition::to(TaskStatus::Backlog))
        .await
        .unwrap_err();
    assert!(
        matches!(err, TaskError::InvalidTransition { .. }),
        "no self transitions: {err}"
    );
    assert_eq!(fx.status(t.id).await, TaskStatus::Backlog);
    let missing = fx
        .svc
        .transition(TaskId::new(), Transition::to(TaskStatus::Ready))
        .await
        .unwrap_err();
    assert!(matches!(
        missing,
        TaskError::NotFound { entity: "task", .. }
    ));
}

#[tokio::test]
async fn terminal_states_are_final() {
    let fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let done = fx.task("done").await;
    fx.finish(done.id, who).await;
    let cancelled = fx.task("cancelled").await;
    fx.svc.cancel(cancelled.id, "not needed").await.unwrap();
    for id in [done.id, cancelled.id] {
        for to in TaskStatus::ALL {
            let err = fx.svc.transition(id, Transition::to(to)).await.unwrap_err();
            assert!(
                matches!(err, TaskError::InvalidTransition { .. }),
                "{to}: {err}"
            );
        }
        assert!(matches!(
            fx.svc.assign(id, who).await.unwrap_err(),
            TaskError::Conflict(_)
        ));
    }
}

#[tokio::test]
async fn work_cannot_start_while_dependencies_are_incomplete() {
    let fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let dep = fx.task("design").await;
    let t = fx.task_depending_on("build", &[dep.id]).await;
    assert_eq!(t.status, TaskStatus::Backlog);

    for to in [TaskStatus::Ready, TaskStatus::Waiting] {
        let r = fx.svc.transition(t.id, Transition::to(to)).await;
        if to == TaskStatus::Ready {
            match r.unwrap_err() {
                TaskError::DependenciesIncomplete { task, to, blocking } => {
                    assert_eq!(
                        (task, to, blocking),
                        (t.id, TaskStatus::Ready, vec![dep.id])
                    );
                }
                other => panic!("unexpected {other}"),
            }
        } else {
            r.unwrap();
        }
    }
    // Pre-assigning is allowed, but the status does not move...
    let assigned = fx.svc.assign(t.id, who).await.unwrap();
    assert_eq!(
        (assigned.status, assigned.assignee),
        (TaskStatus::Waiting, Some(who))
    );
    // ...and neither Assigned nor InProgress can be forced.
    for to in [TaskStatus::Assigned, TaskStatus::InProgress] {
        let err = fx
            .svc
            .transition(t.id, Transition::to(to))
            .await
            .unwrap_err();
        assert!(
            matches!(err, TaskError::DependenciesIncomplete { .. }),
            "{to}: {err}"
        );
        assert!(err.to_string().contains("1 incomplete dependency"), "{err}");
    }
    assert_eq!(fx.status(t.id).await, TaskStatus::Waiting);
}

#[tokio::test]
async fn starting_work_requires_an_assignee() {
    let fx = Fx::new().await;
    let t = fx.task("t").await;
    fx.go(t.id, TaskStatus::Ready).await;
    for to in [TaskStatus::Assigned, TaskStatus::InProgress] {
        let err = fx
            .svc
            .transition(t.id, Transition::to(to))
            .await
            .unwrap_err();
        assert!(matches!(err, TaskError::Invalid(_)), "{err}");
    }
}

#[tokio::test]
async fn completing_a_task_promotes_dependents_whose_dependencies_are_all_complete() {
    let mut fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let a = fx.task("a").await;
    let b = fx.task("b").await;
    let only_a = fx.task_depending_on("needs a", &[a.id]).await;
    let both = fx.task_depending_on("needs a and b", &[a.id, b.id]).await;
    let planned = fx.task_depending_on("planned, needs a", &[a.id]).await;
    fx.go(planned.id, TaskStatus::Planned).await;
    let waiting = fx.task_depending_on("waiting, needs a", &[a.id]).await;
    fx.go(waiting.id, TaskStatus::Waiting).await;

    fx.start(a.id, who).await;
    fx.drain();
    let outcome = fx.svc.complete(a.id, TaskResult::default()).await.unwrap();
    assert_eq!(outcome.task.status, TaskStatus::Completed);
    assert!(outcome.task.completed_at.is_some());
    assert_eq!(
        outcome.affected(TaskStatus::Ready),
        vec![only_a.id, planned.id, waiting.id]
    );
    assert_eq!(fx.status(only_a.id).await, TaskStatus::Ready);
    assert_eq!(fx.status(planned.id).await, TaskStatus::Ready);
    assert_eq!(fx.status(waiting.id).await, TaskStatus::Ready);
    assert_eq!(
        fx.status(both.id).await,
        TaskStatus::Backlog,
        "b is not complete yet"
    );

    // One event for the completion and one per promoted dependent, with ids in the payload.
    let events = fx.drain_kind(EventKind::TaskStatusChanged);
    assert_eq!(events.len(), 4);
    assert_eq!(events[0].payload["task_id"], serde_json::json!(a.id));
    assert_eq!(events[0].payload["to"], "completed");
    let promoted = events
        .iter()
        .find(|e| e.payload["task_id"] == serde_json::json!(only_a.id))
        .unwrap();
    assert_eq!(
        (
            promoted.payload["from"].as_str(),
            promoted.payload["to"].as_str()
        ),
        (Some("backlog"), Some("ready"))
    );
    assert_eq!(promoted.payload["cause"], "dependency_change");
    assert!(
        promoted
            .summary
            .contains("\"needs a\" moved from backlog to ready"),
        "{}",
        promoted.summary
    );

    let outcome = fx.finish_outcome(b.id, who).await;
    assert_eq!(outcome, vec![both.id]);
    assert_eq!(fx.status(both.id).await, TaskStatus::Ready);
}

#[tokio::test]
async fn pre_assigned_dependents_are_promoted_to_assigned() {
    let fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let dep = fx.task("dep").await;
    let t = fx.task_depending_on("t", &[dep.id]).await;
    fx.svc.assign(t.id, who).await.unwrap();
    fx.finish(dep.id, who).await;
    let t = fx.svc.get_task(t.id).await.unwrap();
    assert_eq!(
        (t.status, t.assignee),
        (TaskStatus::Assigned, Some(who)),
        "Ready is reserved for unowned work"
    );
}

#[tokio::test]
async fn manual_holds_are_not_lifted_by_dependency_completion() {
    let fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let dep = fx.task("dep").await;
    let held = fx.task_depending_on("held", &[dep.id]).await;
    let t = fx
        .svc
        .transition(
            held.id,
            Transition::to(TaskStatus::Blocked).with_reason("awaiting legal sign-off"),
        )
        .await
        .unwrap()
        .task;
    let reason = t.status_reason.unwrap();
    assert_eq!(
        (reason.source, reason.message.as_str()),
        (ReasonSource::Manual, "awaiting legal sign-off")
    );

    let outcome = fx.finish_outcome(dep.id, who).await;
    assert!(outcome.is_empty());
    assert_eq!(fx.status(held.id).await, TaskStatus::Blocked);
    assert!(
        fx.svc
            .refresh_readiness(fx.company)
            .await
            .unwrap()
            .is_empty()
    );
    // A person lifts it explicitly.
    assert_eq!(
        fx.go(held.id, TaskStatus::Ready).await.status,
        TaskStatus::Ready
    );
}
