//! Completion evidence and verification.

use super::*;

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
