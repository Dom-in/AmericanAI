//! Crash recovery: completed steps are never re-executed, interrupted
//! idempotent steps are repeated under the same idempotency key, and
//! interrupted non-idempotent steps stop for a human.

use super::*;

/// Start driving a run whose `hang_step` never returns, wait until that step
/// is executing, then kill the driver: the database now looks exactly as it
/// would after the process died mid-step.
async fn crash_during(f: &Fx, run: WorkflowRunId, hang_step: &str) {
    f.exec.script(hang_step, vec![Behave::Hang]);
    let before = f.exec.of(hang_step).len();
    let driver = tokio::spawn({
        let svc = f.svc.clone();
        async move { svc.drive(run).await }
    });
    eventually("the step to start executing", async || {
        f.exec.of(hang_step).len() > before
    })
    .await;
    driver.abort();
    assert!(driver.await.unwrap_err().is_cancelled());
    assert_eq!(
        f.status(run).await,
        RunStatus::Running,
        "the crash left the run marked running"
    );
    assert_eq!(f.step(run, hang_step).await.status, StepStatus::Running);
}

fn three(middle_kind: &str) -> WorkflowSpec {
    manual(
        "Three",
        vec![
            echo("first", json!({})).then("middle"),
            Step::action("middle", middle_kind, json!({"n": 1})).then("last"),
            echo("last", json!({})),
        ],
    )
}

#[tokio::test]
async fn an_interrupted_idempotent_step_is_repeated_with_the_same_key_after_a_real_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("automation.db");
    let f = Fx::open(&path, Parts::new()).await;
    let wf = f.create(three("test.echo")).await;
    let run = f.start(&wf, json!({})).await;
    crash_during(&f, run, "middle").await;
    assert_eq!(f.exec.order(), ["first", "middle"]);

    let f = f.restart(&path).await;
    // Without recover(), the scheduler does not touch a run it believes is executing.
    assert!(f.tick().await.driven.is_empty());

    let report = f.svc.recover().await.unwrap();
    assert_eq!(
        report,
        RecoveryReport {
            requeued: vec![run],
            ..Default::default()
        }
    );
    let interrupted = f.step(run, "middle").await;
    assert_eq!(
        (
            interrupted.status,
            interrupted.attempts,
            interrupted.interruptions
        ),
        (StepStatus::Interrupted, 1, 1)
    );

    f.tick().await;
    assert_eq!(f.status(run).await, RunStatus::Succeeded);
    assert_eq!(
        f.exec.order(),
        ["first", "middle", "middle", "last"],
        "`first` completed before the crash and must not run again"
    );

    let attempts = f.exec.of("middle");
    assert_eq!(
        attempts[0].ctx.idempotency_key, attempts[1].ctx.idempotency_key,
        "same attempt, same key: the app can dedupe"
    );
    assert_eq!((attempts[0].ctx.attempt, attempts[1].ctx.attempt), (1, 1));
    assert!(!attempts[0].ctx.resumed_after_interruption);
    assert!(attempts[1].ctx.resumed_after_interruption);
    assert_eq!(f.step(run, "middle").await.attempts, 1);
    assert_eq!(
        f.run(run).await.attempts,
        3,
        "three distinct attempts: first, middle, last"
    );

    // Recovering again finds nothing.
    assert_eq!(f.svc.recover().await.unwrap(), RecoveryReport::default());
    f.db.close().await;
}

#[tokio::test]
async fn an_interrupted_non_idempotent_step_waits_for_a_human_decision() {
    let mut f = Fx::new().await;
    let wf = f.create(three("test.send")).await;

    // Three runs, three decisions.
    let mut runs = Vec::new();
    for _ in 0..3 {
        let run = f.start(&wf, json!({})).await;
        crash_during(&f, run, "middle").await;
        runs.push(run);
    }
    let (retry, mark, give_up) = (runs[0], runs[1], runs[2]);
    f.fresh_service();
    let before = f.exec.count();

    let report = f.svc.recover().await.unwrap();
    assert_eq!(report.needs_verification, runs);
    assert!(report.requeued.is_empty() && report.failed.is_empty());
    let r = f.run(retry).await;
    assert_eq!(r.status, RunStatus::NeedsVerification);
    assert!(r.error.unwrap().contains("not declared idempotent"));
    assert_eq!(
        f.step(retry, "middle").await.status,
        StepStatus::Interrupted
    );

    // However long we wait, the engine does not re-send on its own.
    f.advance(Duration::days(1));
    f.tick().await;
    assert_eq!(f.exec.count(), before);
    assert!(matches!(
        f.svc.approve(retry, "x", None).await,
        Err(AutomationError::Conflict(_))
    ));

    // 1. "It did not go out": run it again (same key, flagged as resumed).
    f.svc
        .resolve_verification(retry, VerificationDecision::Retry)
        .await
        .unwrap();
    // 2. "It did go out": record that and continue without executing it.
    f.svc
        .resolve_verification(
            mark,
            VerificationDecision::MarkSucceeded {
                output: json!({"message_id": "m-1"}),
            },
        )
        .await
        .unwrap();
    // 3. Give up.
    let failed = f
        .svc
        .resolve_verification(give_up, VerificationDecision::Fail)
        .await
        .unwrap();
    assert_eq!(failed.status, RunStatus::Failed);
    f.tick().await;

    assert_eq!(f.status(retry).await, RunStatus::Succeeded);
    let again: Vec<Call> = f
        .exec
        .of("middle")
        .into_iter()
        .filter(|c| c.ctx.run_id == retry)
        .collect();
    assert_eq!(again.len(), 2);
    assert_eq!(again[0].ctx.idempotency_key, again[1].ctx.idempotency_key);
    assert!(again[1].ctx.resumed_after_interruption);

    assert_eq!(f.status(mark).await, RunStatus::Succeeded);
    assert_eq!(
        f.exec
            .calls()
            .into_iter()
            .filter(|c| c.ctx.run_id == mark)
            .map(|c| c.ctx.step_id)
            .collect::<Vec<_>>(),
        ["first", "middle", "last"]
    );
    assert_eq!(
        f.step(mark, "middle").await.output,
        Some(json!({"message_id": "m-1"}))
    );

    assert_eq!(
        f.exec
            .calls()
            .into_iter()
            .filter(|c| c.ctx.run_id == give_up)
            .count(),
        2,
        "first + the interrupted attempt, nothing more"
    );
    assert!(matches!(
        f.svc
            .resolve_verification(give_up, VerificationDecision::Retry)
            .await,
        Err(AutomationError::Conflict(_))
    ));
}

#[tokio::test]
async fn a_run_interrupted_between_steps_continues_at_the_next_step() {
    let mut f = Fx::new().await;
    let wf = f
        .create(manual(
            "Between",
            vec![
                echo("first", json!({})).then("pause"),
                Step::new("pause", StepKind::Delay { seconds: 60 }).then("last"),
                echo("last", json!({})),
            ],
        ))
        .await;
    let run = f.start(&wf, json!({})).await;
    f.tick().await;
    f.advance(Duration::seconds(60));
    // The process dies right after the delay was recorded as finished and the
    // run was pointed at `last`, before `last` started.
    sqlx::query("UPDATE automation_step_runs SET status = 'succeeded' WHERE run_id = ? AND step_id = 'pause'").bind(run.to_string()).execute(f.db.pool()).await.unwrap();
    sqlx::query("UPDATE automation_runs SET status = 'running', current_step = 'last', wake_at = NULL WHERE id = ?").bind(run.to_string()).execute(f.db.pool()).await.unwrap();
    f.fresh_service();

    assert_eq!(f.svc.recover().await.unwrap().requeued, vec![run]);
    f.tick().await;
    assert_eq!(f.status(run).await, RunStatus::Succeeded);
    assert_eq!(f.exec.order(), ["first", "last"]);
}

#[tokio::test]
async fn a_step_that_keeps_getting_interrupted_eventually_fails_the_run() {
    let mut f = Fx::with_config(|c| c.max_interruptions = 2).await;
    let wf = f.create(three("test.echo")).await;
    let run = f.start(&wf, json!({})).await;
    for expected in 1..=2 {
        crash_during(&f, run, "middle").await;
        f.fresh_service();
        assert_eq!(f.svc.recover().await.unwrap().requeued, vec![run]);
        assert_eq!(f.step(run, "middle").await.interruptions, expected);
    }
    crash_during(&f, run, "middle").await;
    f.fresh_service();
    let report = f.svc.recover().await.unwrap();
    assert_eq!(report.failed, vec![run]);
    let r = f.run(run).await;
    assert_eq!(r.status, RunStatus::Failed);
    assert_eq!(
        r.error.as_deref(),
        Some("step 'middle' was interrupted 3 times; giving up")
    );
    assert_eq!(f.exec.of("first").len(), 1);
}

#[tokio::test]
async fn driving_an_orphaned_run_directly_applies_the_same_rules() {
    let mut f = Fx::new().await;
    let wf = f.create(three("test.send")).await;
    let run = f.start(&wf, json!({})).await;
    crash_during(&f, run, "middle").await;
    f.fresh_service();
    // No recover() call: drive() itself must not blindly re-run the send.
    let before = f.exec.count();
    f.svc.drive(run).await.unwrap();
    assert_eq!(f.status(run).await, RunStatus::NeedsVerification);
    assert_eq!(f.exec.count(), before);
}
