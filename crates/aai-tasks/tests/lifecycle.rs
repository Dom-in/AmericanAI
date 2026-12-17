//! Status transitions, dependency gating, readiness propagation and the evidence gate.

mod common;

use aai_core::id::TaskId;
use aai_core::{CoreError, EventKind};
use aai_tasks::{
    CriterionProblem, FailureCategory, FailureInfo, ReasonSource, TaskError, TaskResult,
    TaskStatus, TestResults, Transition,
};
use common::{Fx, evidence, passing};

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

#[tokio::test]
async fn completion_requires_passing_evidence_for_every_criterion() {
    let fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let t = fx
        .task_with_criteria(
            "ship login",
            &["unit tests pass", "docs updated", "reviewed by lead"],
        )
        .await;
    fx.start(t.id, who).await;

    // Saying so is not enough.
    let err = fx
        .svc
        .transition(t.id, Transition::to(TaskStatus::Completed))
        .await
        .unwrap_err();
    match &err {
        TaskError::UnverifiedCriteria { task, unverified } => {
            assert_eq!(*task, t.id);
            assert_eq!(
                unverified.iter().map(|u| u.index).collect::<Vec<_>>(),
                vec![0, 1, 2]
            );
        }
        other => panic!("unexpected {other}"),
    }

    // Partial and failing evidence is itemised precisely.
    let partial = TaskResult {
        summary: "mostly done".into(),
        evidence: vec![
            evidence(Some(0), true),
            evidence(Some(1), false),
            evidence(None, true),
        ],
        ..Default::default()
    };
    let err = fx.svc.complete(t.id, partial).await.unwrap_err();
    match &err {
        TaskError::UnverifiedCriteria { unverified, .. } => {
            assert_eq!(unverified.len(), 2);
            assert_eq!(
                (unverified[0].index, unverified[0].problem),
                (1, CriterionProblem::FailingEvidence)
            );
            assert_eq!(
                (unverified[1].index, unverified[1].problem),
                (2, CriterionProblem::NoEvidence)
            );
        }
        other => panic!("unexpected {other}"),
    }
    let msg = err.to_string();
    assert!(
        msg.contains("#1 \"docs updated\" (failing evidence)")
            && msg.contains("#2 \"reviewed by lead\" (no evidence)"),
        "{msg}"
    );
    assert_eq!(CoreError::from(err).code(), "conflict");

    // The rejected attempt changed nothing.
    let stored = fx.svc.get_task(t.id).await.unwrap();
    assert_eq!(
        (stored.status, stored.result, stored.completed_at),
        (TaskStatus::InProgress, None, None)
    );

    // Full passing evidence completes it.
    let done = fx.svc.complete(t.id, passing(3)).await.unwrap().task;
    assert_eq!(done.status, TaskStatus::Completed);
    assert_eq!(done.result.unwrap().evidence.len(), 3);
    assert!(fx.svc.task_detail(t.id).await.unwrap().verified);
}

#[tokio::test]
async fn evidence_recorded_earlier_counts_at_completion() {
    let fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let t = fx.task_with_criteria("t", &["works"]).await;
    fx.start(t.id, who).await;
    fx.go(t.id, TaskStatus::Reviewing).await;
    let detail = fx.svc.task_detail(t.id).await.unwrap();
    assert_eq!(detail.unverified_criteria.len(), 1);
    fx.svc.record_result(t.id, passing(1)).await.unwrap();
    assert!(
        fx.svc
            .task_detail(t.id)
            .await
            .unwrap()
            .unverified_criteria
            .is_empty()
    );
    assert_eq!(
        fx.go(t.id, TaskStatus::Completed).await.status,
        TaskStatus::Completed
    );
    // A finished task's result is frozen.
    assert!(matches!(
        fx.svc.record_result(t.id, passing(1)).await.unwrap_err(),
        TaskError::Conflict(_)
    ));
}

#[tokio::test]
async fn completion_is_refused_for_failing_tests_recorded_failures_and_bad_evidence() {
    let fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let t = fx.task_with_criteria("t", &["works"]).await;
    fx.start(t.id, who).await;

    let mut r = passing(1);
    r.test_results = Some(TestResults {
        passed: 10,
        failed: 2,
        skipped: 0,
        details: None,
    });
    let err = fx.svc.complete(t.id, r).await.unwrap_err();
    assert!(err.to_string().contains("2 failing test(s)"), "{err}");

    let mut r = passing(1);
    r.failure = Some(FailureInfo {
        category: FailureCategory::Tool,
        message: "compiler crashed".into(),
    });
    let err = fx.svc.complete(t.id, r).await.unwrap_err();
    assert!(err.to_string().contains("records a failure"), "{err}");

    let mut r = passing(1);
    r.evidence.push(evidence(Some(7), true));
    let err = fx.svc.complete(t.id, r).await.unwrap_err();
    assert!(
        matches!(err, TaskError::Invalid(_)) && err.to_string().contains("criterion #7"),
        "{err}"
    );

    assert_eq!(fx.status(t.id).await, TaskStatus::InProgress);
}

#[tokio::test]
async fn task_without_criteria_completes_but_is_reported_unverified() {
    let fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let t = fx.task("chore").await;
    fx.finish(t.id, who).await;
    let detail = fx.svc.task_detail(t.id).await.unwrap();
    assert_eq!(detail.task.status, TaskStatus::Completed);
    assert!(!detail.verified);
}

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

impl Fx {
    /// Finish a task and return the ids of dependents that became Ready.
    async fn finish_outcome(&self, id: TaskId, who: aai_core::id::EmployeeId) -> Vec<TaskId> {
        self.start(id, who).await;
        self.svc
            .complete(id, TaskResult::default())
            .await
            .unwrap()
            .affected(TaskStatus::Ready)
    }
}
