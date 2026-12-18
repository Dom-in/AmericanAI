//! Running workflows: ordering, templating, branches, silent outcomes, retries,
//! timeouts, cancellation, emergency stop, version pinning, concurrency, caps.

use super::*;

fn retrying(max_attempts: u32) -> RetryPolicy {
    RetryPolicy {
        max_attempts,
        initial_delay_secs: 10,
        multiplier: 2.0,
        max_delay_secs: 600,
        jitter: 0.0,
    }
}

#[tokio::test]
async fn steps_run_in_order_and_outputs_flow_through_templates() {
    let f = Fx::new().await;
    let mut bus = f.bus.subscribe();
    let wf = f
        .create(manual(
            "Pipeline",
            vec![
                echo("create", json!({"title": "{{ trigger.payload.issue.title }}", "number": "{{ payload.issue.number }}"})).then("notify"),
                echo("notify", json!({"text": "Task {{ steps.create.output.task_id }} for #{{ payload.issue.number }}", "labels": "{{ payload.issue.labels }}"})),
            ],
        ))
        .await;
    f.exec.script("create", vec![ok(json!({"task_id": "T-7"}))]);

    let run = f
        .start(
            &wf,
            json!({"issue": {"title": "Crash", "number": 42, "labels": ["bug"]}}),
        )
        .await;
    assert_eq!(
        f.status(run).await,
        RunStatus::Queued,
        "triggering only queues"
    );
    assert_eq!(f.exec.count(), 0);

    let report = f.tick().await;
    assert_eq!(report.driven, vec![run]);

    let calls = f.exec.calls();
    assert_eq!(f.exec.order(), ["create", "notify"]);
    assert_eq!(calls[0].kind, "test.echo");
    assert_eq!(
        calls[0].params,
        json!({"title": "Crash", "number": 42}),
        "a whole-string placeholder keeps the JSON type"
    );
    assert_eq!(
        calls[1].params,
        json!({"text": "Task T-7 for #42", "labels": ["bug"]})
    );

    // What the executor is told about its surroundings.
    let ctx = &calls[0].ctx;
    assert_eq!(
        (ctx.run_id, ctx.workflow_id, ctx.workflow_version),
        (run, wf.id, 1)
    );
    assert_eq!(ctx.workflow_name, "Pipeline");
    assert_eq!((ctx.step_id.as_str(), ctx.attempt), ("create", 1));
    assert_eq!(ctx.idempotency_key, format!("{run}:create:1"));
    assert!(!ctx.resumed_after_interruption);
    assert!(!ctx.unprompted, "a manual run was asked for");
    assert_eq!(ctx.trigger.actor.as_deref(), Some("tester"));
    assert!(ctx.approval.is_none());

    let detail = f.svc.get_run(run).await.unwrap();
    assert_eq!(detail.run.status, RunStatus::Succeeded);
    assert_eq!(detail.run.current_step, None);
    assert_eq!((detail.run.steps_started, detail.run.attempts), (2, 2));
    assert_eq!(detail.run.started_at, Some(f.now()));
    assert_eq!(detail.run.finished_at, Some(f.now()));
    assert_eq!(
        detail
            .steps
            .iter()
            .map(|s| (s.step_id.as_str(), s.seq, s.status, s.attempts))
            .collect::<Vec<_>>(),
        [
            ("create", 0, StepStatus::Succeeded, 1),
            ("notify", 1, StepStatus::Succeeded, 1)
        ]
    );
    assert_eq!(
        detail.steps[0].input,
        Some(json!({"title": "Crash", "number": 42}))
    );
    assert_eq!(detail.steps[0].output, Some(json!({"task_id": "T-7"})));
    assert_eq!(detail.workflow.unwrap().version, 1);

    // Announced on the bus, with ids.
    let events = drain(&mut bus);
    assert_eq!(
        events.iter().map(|e| e.kind).collect::<Vec<_>>(),
        [EventKind::WorkflowTriggered, EventKind::WorkflowCompleted]
    );
    for e in &events {
        assert_eq!(e.payload["workflow_id"], json!(wf.id));
        assert_eq!(e.payload["workflow_run_id"], json!(run));
        assert_eq!(e.payload["unprompted"], false);
    }
    assert_eq!(events[1].payload["status"], "succeeded");
    assert_eq!(events[1].payload["silent"], false);

    // Finished runs are left alone.
    f.tick().await;
    assert_eq!(f.exec.count(), 2);
}

#[tokio::test]
async fn branches_follow_the_condition() {
    let f = Fx::new().await;
    let wf = f
        .create(manual(
            "Triage",
            vec![
                Step::new(
                    "is-bug",
                    StepKind::Branch {
                        condition: r#"payload.labels contains "bug" and payload.priority >= 2"#
                            .into(),
                        then: Some("urgent".into()),
                        otherwise: Some("is-question".into()),
                    },
                ),
                echo("urgent", json!({})),
                Step::new(
                    "is-question",
                    StepKind::Branch {
                        condition: r#"payload.labels contains "question""#.into(),
                        then: Some("answer".into()),
                        otherwise: None,
                    },
                ),
                echo("answer", json!({})),
            ],
        ))
        .await;

    let bug = f
        .start(&wf, json!({"labels": ["bug"], "priority": 3}))
        .await;
    let question = f.start(&wf, json!({"labels": ["question"]})).await;
    let other = f.start(&wf, json!({"labels": []})).await;
    let malformed = f.start(&wf, json!("not even an object")).await;
    f.tick().await;

    let by_run = |id| {
        f.exec
            .calls()
            .into_iter()
            .filter(|c| c.ctx.run_id == id)
            .map(|c| c.ctx.step_id)
            .collect::<Vec<_>>()
    };
    assert_eq!(by_run(bug), ["urgent"]);
    assert_eq!(by_run(question), ["answer"]);
    assert!(by_run(other).is_empty());
    assert!(
        by_run(malformed).is_empty(),
        "missing fields are false, not a crash"
    );
    for id in [bug, question, other, malformed] {
        assert_eq!(f.status(id).await, RunStatus::Succeeded);
    }
    assert_eq!(
        f.step(bug, "is-bug").await.output,
        Some(json!({"result": true}))
    );
    assert_eq!(
        f.step(question, "is-bug").await.output,
        Some(json!({"result": false}))
    );
    let steps: Vec<String> = f
        .svc
        .get_run(question)
        .await
        .unwrap()
        .steps
        .into_iter()
        .map(|s| s.step_id)
        .collect();
    assert_eq!(
        steps,
        ["is-bug", "is-question", "answer"],
        "only the path taken is recorded"
    );
}

#[tokio::test]
async fn nothing_to_report_ends_the_run_silently() {
    let f = Fx::new().await;
    let mut bus = f.bus.subscribe();
    let wf = f
        .create(manual(
            "Morning research",
            vec![
                echo("research", json!({})).then("notify"),
                echo(
                    "notify",
                    json!({"body": "{{ steps.research.output.summary }}"}),
                ),
            ],
        ))
        .await;

    f.exec.script(
        "research",
        vec![
            Behave::Out(ActionOutcome::NothingToReport),
            ok(json!({"summary": "Big news"})),
        ],
    );
    let quiet = f.start(&wf, json!({})).await;
    f.tick().await;
    assert_eq!(f.status(quiet).await, RunStatus::SucceededSilently);
    assert_eq!(f.exec.order(), ["research"], "the notify step must not run");
    let done: Vec<Event> = drain(&mut bus)
        .into_iter()
        .filter(|e| e.kind == EventKind::WorkflowCompleted)
        .collect();
    assert_eq!(done.len(), 1);
    assert_eq!(done[0].payload["silent"], true);
    assert_eq!(done[0].payload["status"], "succeeded_silently");

    // The next day there is news: the same workflow notifies.
    let loud = f.start(&wf, json!({})).await;
    f.tick().await;
    assert_eq!(f.status(loud).await, RunStatus::Succeeded);
    assert_eq!(f.exec.of("notify")[0].params, json!({"body": "Big news"}));
    let done: Vec<Event> = drain(&mut bus)
        .into_iter()
        .filter(|e| e.kind == EventKind::WorkflowCompleted)
        .collect();
    assert_eq!(done[0].payload["silent"], false);
}

#[tokio::test]
async fn stop_steps_end_runs_with_the_chosen_outcome() {
    let f = Fx::new().await;
    let mut bus = f.bus.subscribe();
    let spec = |outcome| {
        manual(
            "Stopper",
            vec![Step::new(
                "end",
                StepKind::Stop {
                    outcome,
                    message: "enough".into(),
                },
            )],
        )
    };
    let mut seen = Vec::new();
    for outcome in [
        StopOutcome::Success,
        StopOutcome::Silent,
        StopOutcome::Failure,
    ] {
        let wf = f.create(spec(outcome)).await;
        let run = f.start(&wf, json!({})).await;
        f.tick().await;
        seen.push((f.status(run).await, f.run(run).await.error));
    }
    assert_eq!(
        seen,
        [
            (RunStatus::Succeeded, None),
            (RunStatus::SucceededSilently, None),
            (RunStatus::Failed, Some("enough".to_string()))
        ]
    );
    let kinds: Vec<_> = drain(&mut bus)
        .into_iter()
        .filter(|e| e.kind != EventKind::WorkflowTriggered)
        .map(|e| e.kind)
        .collect();
    assert_eq!(
        kinds,
        [
            EventKind::WorkflowCompleted,
            EventKind::WorkflowCompleted,
            EventKind::WorkflowFailed
        ]
    );
}

#[tokio::test]
async fn retryable_failures_back_off_exponentially_on_the_injected_clock() {
    let f = Fx::new().await;
    let mut spec = manual(
        "Flaky",
        vec![
            echo("call", json!({})).then("after"),
            echo("after", json!({})),
        ],
    );
    spec.retry = retrying(4);
    let wf = f.create(spec).await;
    f.exec.script(
        "call",
        vec![
            fail("rate limited", true),
            fail("still limited", true),
            ok(json!({"done": true})),
        ],
    );
    let run = f.start(&wf, json!({})).await;
    let t0 = f.now();

    f.tick().await;
    let r = f.run(run).await;
    assert_eq!(
        (r.status, r.wake_at),
        (RunStatus::Sleeping, Some(t0 + Duration::seconds(10)))
    );
    let s = f.step(run, "call").await;
    assert_eq!(
        (s.status, s.attempts, s.error.as_deref()),
        (StepStatus::Retrying, 1, Some("rate limited"))
    );

    // Not yet: ticking early does nothing.
    f.advance(Duration::seconds(9));
    assert!(f.tick().await.driven.is_empty());
    assert_eq!(f.exec.count(), 1);

    // Second attempt fails; the wait doubles.
    f.advance(Duration::seconds(1));
    f.tick().await;
    assert_eq!(f.exec.count(), 2);
    assert_eq!(
        f.run(run).await.wake_at,
        Some(t0 + Duration::seconds(10 + 20))
    );

    f.advance(Duration::seconds(20));
    f.tick().await;
    assert_eq!(f.status(run).await, RunStatus::Succeeded);
    assert_eq!(f.exec.order(), ["call", "call", "call", "after"]);

    // Each attempt had its own idempotency key.
    let keys: Vec<String> = f
        .exec
        .of("call")
        .into_iter()
        .map(|c| c.ctx.idempotency_key)
        .collect();
    assert_eq!(
        keys,
        [
            format!("{run}:call:1"),
            format!("{run}:call:2"),
            format!("{run}:call:3")
        ]
    );
    let s = f.step(run, "call").await;
    assert_eq!(
        (s.status, s.attempts, s.error),
        (StepStatus::Succeeded, 3, None)
    );
    assert_eq!(f.run(run).await.attempts, 4);
}

#[tokio::test]
async fn retries_stop_at_max_attempts_and_non_retryable_failures_do_not_retry() {
    let f = Fx::new().await;
    let mut bus = f.bus.subscribe();
    let mut spec = manual(
        "Doomed",
        vec![
            echo("call", json!({})).then("after"),
            echo("after", json!({})),
        ],
    );
    spec.retry = retrying(2);
    let wf = f.create(spec).await;

    f.exec
        .script("call", vec![fail("down", true), fail("still down", true)]);
    let exhausted = f.start(&wf, json!({})).await;
    f.tick().await;
    f.advance(Duration::seconds(10));
    f.tick().await;
    let r = f.run(exhausted).await;
    assert_eq!(r.status, RunStatus::Failed);
    assert_eq!(r.error.as_deref(), Some("still down (after 2 attempts)"));
    assert_eq!(r.failed_step.as_deref(), Some("call"));
    assert_eq!(
        f.exec.count(),
        2,
        "no third attempt, and the next step never ran"
    );
    let failed: Vec<Event> = drain(&mut bus)
        .into_iter()
        .filter(|e| e.kind == EventKind::WorkflowFailed)
        .collect();
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].payload["step_id"], "call");
    assert_eq!(failed[0].payload["workflow_run_id"], json!(exhausted));
    assert_eq!(failed[0].payload["error"], "still down (after 2 attempts)");

    // A step-level policy overrides the workflow's.
    let mut spec = manual(
        "Once",
        vec![echo("call", json!({})).with_retry(RetryPolicy::none())],
    );
    spec.retry = retrying(5);
    let once = f.create(spec).await;
    f.exec.script("call", vec![fail("down", true)]);
    let before = f.exec.count();
    let run = f.start(&once, json!({})).await;
    f.tick().await;
    assert_eq!(f.status(run).await, RunStatus::Failed);
    assert_eq!(
        f.exec.count(),
        before + 1,
        "retryable, but this step allows a single attempt"
    );

    // Non-retryable: fails at once even with attempts left.
    f.exec.script("call", vec![fail("bad request", false)]);
    let fatal = f.start(&wf, json!({})).await;
    let before = f.exec.count();
    f.tick().await;
    assert_eq!(f.status(fatal).await, RunStatus::Failed);
    assert_eq!(f.run(fatal).await.error.as_deref(), Some("bad request"));
    assert_eq!(f.exec.count(), before + 1);
}

#[tokio::test]
async fn a_hanging_idempotent_action_times_out_and_is_retried() {
    let f =
        Fx::with_config(|c| c.default_step_timeout = std::time::Duration::from_millis(40)).await;
    let mut spec = manual("Slow", vec![echo("call", json!({}))]);
    spec.retry = retrying(2);
    let wf = f.create(spec).await;
    f.exec.script("call", vec![Behave::Hang]);
    let run = f.start(&wf, json!({})).await;
    f.tick().await;
    let s = f.step(run, "call").await;
    assert_eq!(s.status, StepStatus::Retrying);
    assert!(s.error.unwrap().starts_with("timed out after"));
    f.advance(Duration::seconds(10));
    f.tick().await;
    assert_eq!(f.status(run).await, RunStatus::Succeeded);
    assert_eq!(f.exec.count(), 2);
}

#[tokio::test]
async fn a_hanging_non_idempotent_action_is_never_blindly_repeated() {
    let f =
        Fx::with_config(|c| c.default_step_timeout = std::time::Duration::from_millis(40)).await;
    let mut spec = manual(
        "Send once",
        vec![
            Step::action("send", "test.send", json!({})).then("after"),
            echo("after", json!({})),
        ],
    );
    spec.retry = retrying(5);
    let wf = f.create(spec).await;
    f.exec.script("send", vec![Behave::Hang]);
    let run = f.start(&wf, json!({})).await;
    f.tick().await;
    let r = f.run(run).await;
    assert_eq!(r.status, RunStatus::NeedsVerification);
    assert!(r.error.unwrap().contains("unknown whether it took effect"));
    f.advance(Duration::hours(1));
    f.tick().await;
    assert_eq!(
        f.exec.count(),
        1,
        "nothing re-runs it without a person deciding"
    );

    // The person checked: it did go out.
    f.svc
        .resolve_verification(
            run,
            VerificationDecision::MarkSucceeded {
                output: json!({"sent": true}),
            },
        )
        .await
        .unwrap();
    f.tick().await;
    assert_eq!(f.status(run).await, RunStatus::Succeeded);
    assert_eq!(f.exec.order(), ["send", "after"]);
}

#[tokio::test]
async fn a_panicking_action_fails_its_run_and_the_engine_carries_on() {
    let f = Fx::new().await;
    let wf = f
        .create(manual("Boom", vec![echo("call", json!({}))]))
        .await;
    f.exec.script("call", vec![Behave::Panic]);
    let bad = f.start(&wf, json!({})).await;
    let good = f.start(&wf, json!({})).await;
    f.tick().await;
    assert_eq!(f.status(bad).await, RunStatus::Failed);
    assert_eq!(
        f.run(bad).await.error.as_deref(),
        Some("the action panicked")
    );
    assert_eq!(f.status(good).await, RunStatus::Succeeded);
}

#[tokio::test]
async fn a_missing_template_field_fails_the_step_before_anything_is_executed() {
    let f = Fx::new().await;
    let wf = f
        .create(manual(
            "Strict",
            vec![echo(
                "call",
                json!({"title": "{{ payload.issue.title }}", "body": "{{ payload.issue.body? }}"}),
            )],
        ))
        .await;
    let run = f.start(&wf, json!({"issue": {}})).await;
    f.tick().await;
    let r = f.run(run).await;
    assert_eq!(r.status, RunStatus::Failed);
    assert_eq!(
        r.error.as_deref(),
        Some("template field `payload.issue.title` is missing (in $.title)")
    );
    assert_eq!(f.exec.count(), 0);

    let run = f.start(&wf, json!({"issue": {"title": "T"}})).await;
    f.tick().await;
    assert_eq!(f.status(run).await, RunStatus::Succeeded);
    assert_eq!(
        f.exec.calls()[0].params,
        json!({"title": "T", "body": null}),
        "optional fields become null"
    );
}

#[tokio::test]
async fn delays_and_wait_until_are_durable_sleeps() {
    let f = Fx::new().await;
    let wf = f
        .create(manual(
            "Patient",
            vec![
                Step::new("pause", StepKind::Delay { seconds: 300 }).then("until"),
                Step::new(
                    "until",
                    StepKind::WaitUntil {
                        at: "{{ payload.due }}".into(),
                    },
                )
                .then("past"),
                Step::new(
                    "past",
                    StepKind::WaitUntil {
                        at: "2020-01-01T00:00:00Z".into(),
                    },
                )
                .then("done"),
                echo("done", json!({})),
            ],
        ))
        .await;
    let t0 = f.now();
    let due = t0 + Duration::minutes(30);
    let run = f.start(&wf, json!({"due": due})).await;
    f.tick().await;
    let r = f.run(run).await;
    assert_eq!(
        (r.status, r.current_step.as_deref(), r.wake_at),
        (
            RunStatus::Sleeping,
            Some("pause"),
            Some(t0 + Duration::seconds(300))
        )
    );
    assert_eq!(
        f.svc.next_due().await.unwrap(),
        Some(t0 + Duration::seconds(300))
    );

    f.advance(Duration::seconds(299));
    f.tick().await;
    assert_eq!(f.run(run).await.current_step.as_deref(), Some("pause"));

    f.advance(Duration::seconds(1));
    f.tick().await;
    let r = f.run(run).await;
    assert_eq!(
        (r.current_step.as_deref(), r.wake_at),
        (Some("until"), Some(due))
    );

    f.clock.set(due);
    f.tick().await;
    assert_eq!(
        f.status(run).await,
        RunStatus::Succeeded,
        "a moment in the past does not wait"
    );
    assert_eq!(f.exec.order(), ["done"]);

    // A wait-until that does not resolve to a timestamp fails clearly.
    let bad = f.start(&wf, json!({"due": "next tuesday"})).await;
    f.tick().await;
    f.advance(Duration::seconds(300));
    f.tick().await;
    assert_eq!(f.status(bad).await, RunStatus::Failed);
    assert!(
        f.run(bad)
            .await
            .error
            .unwrap()
            .contains("not an RFC 3339 timestamp")
    );
}

#[tokio::test]
async fn a_run_that_exceeds_its_time_limit_fails() {
    let f = Fx::new().await;
    let mut spec = manual(
        "Bounded",
        vec![
            Step::new("pause", StepKind::Delay { seconds: 3600 }).then("done"),
            echo("done", json!({})),
        ],
    );
    spec.run_timeout_secs = Some(600);
    let wf = f.create(spec).await;
    let run = f.start(&wf, json!({})).await;
    f.tick().await;
    assert_eq!(
        f.run(run).await.wake_at,
        Some(f.now() + Duration::seconds(600)),
        "woken for the deadline, not only for the delay"
    );
    f.advance(Duration::seconds(600));
    f.tick().await;
    let r = f.run(run).await;
    assert_eq!(r.status, RunStatus::Failed);
    assert_eq!(
        r.error.as_deref(),
        Some("run exceeded its time limit of 600 s")
    );
    assert_eq!(r.failed_step.as_deref(), Some("pause"));
    assert_eq!(f.exec.count(), 0);
}

#[tokio::test]
async fn cancelling_a_waiting_run_stops_it_for_good() {
    let f = Fx::new().await;
    let mut bus = f.bus.subscribe();
    let wf = f
        .create(manual(
            "Sleeper",
            vec![
                Step::new("pause", StepKind::Delay { seconds: 60 }).then("done"),
                echo("done", json!({})),
            ],
        ))
        .await;
    let run = f.start(&wf, json!({})).await;
    f.tick().await;

    let cancelled = f.svc.cancel_run(run, "changed my mind").await.unwrap();
    assert_eq!(cancelled.status, RunStatus::Cancelled);
    assert_eq!(cancelled.error.as_deref(), Some("changed my mind"));
    assert_eq!(cancelled.finished_at, Some(f.now()));
    f.advance(Duration::minutes(5));
    f.tick().await;
    assert_eq!(f.exec.count(), 0);
    assert_eq!(f.status(run).await, RunStatus::Cancelled);

    let done: Vec<Event> = drain(&mut bus)
        .into_iter()
        .filter(|e| e.kind == EventKind::WorkflowCompleted)
        .collect();
    assert_eq!(done.len(), 1);
    assert_eq!(
        (
            done[0].payload["status"].as_str(),
            done[0].payload["silent"].as_bool()
        ),
        (Some("cancelled"), Some(true))
    );

    assert!(matches!(
        f.svc.cancel_run(run, "again").await,
        Err(AutomationError::Conflict(_))
    ));
}

#[tokio::test]
async fn cancelling_interrupts_an_action_that_is_executing() {
    let f = Fx::new().await;
    let wf = f
        .create(manual(
            "Long",
            vec![
                echo("call", json!({})).then("after"),
                echo("after", json!({})),
            ],
        ))
        .await;
    f.exec.script("call", vec![Behave::Hang]);
    let run = f.start(&wf, json!({})).await;
    let driver = tokio::spawn({
        let svc = f.svc.clone();
        async move { svc.drive(run).await }
    });
    eventually("the action to start", async || f.exec.count() == 1).await;
    assert_eq!(f.status(run).await, RunStatus::Running);

    f.svc.cancel_run(run, "stop it").await.unwrap();
    driver.await.unwrap().unwrap();
    assert_eq!(f.status(run).await, RunStatus::Cancelled);
    let s = f.step(run, "call").await;
    assert_eq!(
        (s.status, s.error.as_deref()),
        (StepStatus::Failed, Some("cancelled while executing"))
    );
    f.tick().await;
    assert_eq!(f.exec.order(), ["call"], "the next step never starts");
}

#[tokio::test]
async fn emergency_stop_is_checked_before_every_step_and_every_trigger() {
    let f = Fx::new().await;
    let wf = f
        .create(manual(
            "Three",
            vec![
                echo("one", json!({})).then("two"),
                echo("two", json!({})).then("three"),
                echo("three", json!({})),
            ],
        ))
        .await;
    let run = f.start(&wf, json!({})).await;

    // The stop is pulled while step one is executing.
    let estop = f.estop.clone();
    f.exec.on_call(move |_, ctx| {
        if ctx.step_id == "one" {
            estop.store(true, Ordering::SeqCst);
        }
    });
    f.tick().await;
    assert_eq!(f.exec.order(), ["one"], "step two must not start");
    let held = f.run(run).await;
    assert_eq!(
        (held.status, held.current_step.as_deref()),
        (RunStatus::Queued, Some("two"))
    );

    // While engaged: no ticking, no new triggers of any kind.
    f.advance(Duration::minutes(10));
    assert!(f.tick().await.driven.is_empty());
    assert_eq!(
        f.svc
            .trigger_manually(wf.id, json!({}), None)
            .await
            .unwrap(),
        TriggerOutcome::Skipped(SkipReason::EmergencyStop)
    );
    f.svc.drive(run).await.unwrap();
    assert_eq!(f.exec.order(), ["one"]);

    // Released: the run continues where it stopped; step one is not repeated.
    f.estop.store(false, Ordering::SeqCst);
    f.tick().await;
    assert_eq!(f.status(run).await, RunStatus::Succeeded);
    assert_eq!(f.exec.order(), ["one", "two", "three"]);
}

#[tokio::test]
async fn a_run_keeps_the_definition_version_it_started_with() {
    let f = Fx::new().await;
    let v1 = f
        .create(manual(
            "Versioned",
            vec![
                Step::new("pause", StepKind::Delay { seconds: 60 }).then("say"),
                echo("say", json!({"text": "old"})),
            ],
        ))
        .await;
    let old_run = f.start(&v1, json!({})).await;
    f.tick().await;

    // Edited while the first run sleeps: different text and an extra step.
    let mut spec = v1.spec.clone();
    spec.steps = vec![
        echo("say", json!({"text": "new"})).then("extra"),
        echo("extra", json!({})),
    ];
    spec.entry = "say".into();
    let v2 = f.svc.update(v1.id, spec).await.unwrap();
    let new_run = f.start(&v2, json!({})).await;

    f.advance(Duration::seconds(60));
    f.tick().await;
    let by_run = |id| {
        f.exec
            .calls()
            .into_iter()
            .filter(|c| c.ctx.run_id == id)
            .map(|c| (c.ctx.step_id, c.params, c.ctx.workflow_version))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        by_run(old_run),
        [("say".to_string(), json!({"text": "old"}), 1)]
    );
    assert_eq!(
        by_run(new_run),
        [
            ("say".to_string(), json!({"text": "new"}), 2),
            ("extra".to_string(), json!({}), 2)
        ]
    );

    let old = f.svc.get_run(old_run).await.unwrap();
    assert_eq!(old.run.workflow_version, 1);
    assert_eq!(
        old.workflow.unwrap().spec,
        v1.spec,
        "history shows the definition that actually ran"
    );
    assert_eq!(
        f.svc.get_run(new_run).await.unwrap().run.workflow_version,
        2
    );
}

#[tokio::test]
async fn concurrency_policies() {
    let f = Fx::new().await;
    let steps = || {
        vec![
            Step::new("pause", StepKind::Delay { seconds: 60 }).then("work"),
            echo("work", json!({})),
        ]
    };
    let with = |name: &str, policy| {
        let mut spec = manual(name, steps());
        spec.concurrency = policy;
        spec
    };
    let allow = f.create(with("allow", ConcurrencyPolicy::Allow)).await;
    let skip = f
        .create(with("skip", ConcurrencyPolicy::SkipIfRunning))
        .await;
    let queue = f.create(with("queue", ConcurrencyPolicy::Queue)).await;

    // allow: both run side by side.
    let (a1, a2) = (
        f.start(&allow, json!({})).await,
        f.start(&allow, json!({})).await,
    );
    // skip_if_running: the second trigger is dropped, even though the first has not started yet.
    let s1 = f.start(&skip, json!({})).await;
    assert_eq!(
        f.svc
            .trigger_manually(skip.id, json!({}), None)
            .await
            .unwrap(),
        TriggerOutcome::Skipped(SkipReason::AlreadyRunning)
    );
    // queue: accepted, but waits its turn.
    let (q1, q2, q3) = (
        f.start(&queue, json!({})).await,
        f.start(&queue, json!({})).await,
        f.start(&queue, json!({})).await,
    );

    f.tick().await;
    assert_eq!(
        (f.status(a1).await, f.status(a2).await),
        (RunStatus::Sleeping, RunStatus::Sleeping)
    );
    assert_eq!(f.status(s1).await, RunStatus::Sleeping);
    assert_eq!(
        (f.status(q1).await, f.status(q2).await, f.status(q3).await),
        (RunStatus::Sleeping, RunStatus::Queued, RunStatus::Queued)
    );
    assert_eq!(f.runs_of(&skip).await.len(), 1);

    // First wave finishes; exactly one queued run starts.
    f.advance(Duration::seconds(60));
    f.tick().await;
    assert_eq!(
        (f.status(a1).await, f.status(a2).await, f.status(s1).await),
        (
            RunStatus::Succeeded,
            RunStatus::Succeeded,
            RunStatus::Succeeded
        )
    );
    assert_eq!(
        (f.status(q1).await, f.status(q2).await, f.status(q3).await),
        (RunStatus::Succeeded, RunStatus::Sleeping, RunStatus::Queued)
    );

    f.advance(Duration::seconds(60));
    f.tick().await;
    assert_eq!(
        (f.status(q2).await, f.status(q3).await),
        (RunStatus::Succeeded, RunStatus::Sleeping)
    );
    f.advance(Duration::seconds(60));
    f.tick().await;
    assert_eq!(f.status(q3).await, RunStatus::Succeeded);
    let order: Vec<_> = f
        .exec
        .calls()
        .into_iter()
        .filter(|c| c.ctx.workflow_id == queue.id)
        .map(|c| c.ctx.run_id)
        .collect();
    assert_eq!(
        order,
        [q1, q2, q3],
        "queued runs execute in the order they were accepted"
    );

    // Once nothing is running, skip_if_running accepts again.
    assert!(
        f.svc
            .trigger_manually(skip.id, json!({}), None)
            .await
            .unwrap()
            .run()
            .is_some()
    );
}

#[tokio::test]
async fn run_caps_guard_cost_per_hour_and_per_day() {
    let f = Fx::new().await;
    let mut spec = manual("Capped", vec![echo("work", json!({}))]);
    spec.max_runs_per_hour = Some(2);
    spec.max_runs_per_day = Some(3);
    let wf = f.create(spec).await;
    let trigger = async || {
        f.svc
            .trigger_manually(wf.id, json!({}), None)
            .await
            .unwrap()
    };

    assert!(trigger().await.run().is_some());
    f.advance(Duration::minutes(10));
    assert!(trigger().await.run().is_some());
    assert_eq!(
        trigger().await,
        TriggerOutcome::Skipped(SkipReason::RateLimited {
            per: "hour".into(),
            limit: 2
        })
    );

    // The window rolls: an hour after the first run there is room for one more.
    f.advance(Duration::minutes(51));
    assert!(trigger().await.run().is_some());
    // ...but that was the third today.
    f.advance(Duration::hours(2));
    assert_eq!(
        trigger().await,
        TriggerOutcome::Skipped(SkipReason::RateLimited {
            per: "day".into(),
            limit: 3
        })
    );
    f.advance(Duration::hours(22));
    assert!(trigger().await.run().is_some());
    assert_eq!(
        f.runs_of(&wf).await.len(),
        4,
        "skipped triggers leave no run behind"
    );

    // Disabled workflows do not run at all.
    f.svc.disable(wf.id).await.unwrap();
    f.advance(Duration::days(2));
    assert_eq!(
        trigger().await,
        TriggerOutcome::Skipped(SkipReason::Disabled)
    );
}

#[tokio::test]
async fn risky_actions_wait_for_approval_under_the_engine_policy() {
    let f = Fx::new().await;
    let wf = f
        .create(manual(
            "Risky",
            vec![
                Step::action("danger", "test.danger", json!({"what": "deploy"})).then("after"),
                echo("after", json!({})),
            ],
        ))
        .await;
    let run = f.start(&wf, json!({})).await;
    f.tick().await;
    assert_eq!(f.status(run).await, RunStatus::WaitingApproval);
    assert_eq!(f.exec.count(), 0, "nothing risky ran before approval");
    let pending = f.svc.pending_approvals().await.unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(
        (
            pending[0].run.id,
            pending[0].step_id.as_str(),
            pending[0].approval.source
        ),
        (run, "danger", ApprovalSource::Risk)
    );
    assert!(pending[0].approval.prompt.contains("test.danger"));

    f.svc
        .approve(run, "dominik", Some("go ahead".into()))
        .await
        .unwrap();
    f.tick().await;
    assert_eq!(f.status(run).await, RunStatus::Succeeded);
    let call = &f.exec.of("danger")[0];
    let grant = call
        .ctx
        .approval
        .as_ref()
        .expect("the executor is told about the approval");
    assert_eq!(
        (
            grant.decision.by.as_str(),
            grant.decision.approved,
            grant.decision.note.as_deref()
        ),
        ("dominik", true, Some("go ahead"))
    );
    assert!(f.svc.pending_approvals().await.unwrap().is_empty());

    // Rejected: the action never runs.
    let rejected = f.start(&wf, json!({})).await;
    f.tick().await;
    let r = f.svc.reject(rejected, "dominik", None).await.unwrap();
    assert_eq!(
        (r.status, r.error.as_deref()),
        (RunStatus::Cancelled, Some("rejected by dominik"))
    );
    f.tick().await;
    assert_eq!(f.exec.of("danger").len(), 1);

    // A permissive policy lets the same action through.
    let open =
        Fx::with_config(|c| c.approval_policy = aai_core::ApprovalPolicy::AllowWithinLimits).await;
    let wf = open
        .create(manual(
            "Risky",
            vec![Step::action("danger", "test.danger", json!({}))],
        ))
        .await;
    let run = open.start(&wf, json!({})).await;
    open.tick().await;
    assert_eq!(open.status(run).await, RunStatus::Succeeded);
}

#[tokio::test]
async fn an_action_can_ask_for_approval_itself() {
    let f = Fx::new().await;
    let wf = f
        .create(manual(
            "Asks",
            vec![
                echo("pay", json!({"amount": 5})).then("after"),
                echo("after", json!({})),
            ],
        ))
        .await;
    f.exec.script(
        "pay",
        vec![Behave::Out(ActionOutcome::NeedsApproval {
            approval_ref: "APR-9".into(),
        })],
    );
    let run = f.start(&wf, json!({})).await;
    f.tick().await;
    assert_eq!(f.status(run).await, RunStatus::WaitingApproval);
    let pending = f.svc.pending_approvals().await.unwrap();
    assert_eq!(
        (
            pending[0].approval.source,
            pending[0].approval.reference.as_deref()
        ),
        (ApprovalSource::Action, Some("APR-9"))
    );
    f.advance(Duration::hours(5));
    f.tick().await;
    assert_eq!(f.exec.count(), 1, "waiting does not re-run it");

    f.svc.approve(run, "owner", None).await.unwrap();
    f.tick().await;
    assert_eq!(f.status(run).await, RunStatus::Succeeded);
    let calls = f.exec.of("pay");
    assert_eq!(calls.len(), 2);
    assert_eq!(
        calls[1].ctx.approval.as_ref().unwrap().reference.as_deref(),
        Some("APR-9")
    );
    assert_eq!(calls[1].ctx.attempt, 2);

    // An action that keeps asking after being approved is a bug, not a loop.
    f.exec.script(
        "pay",
        vec![
            Behave::Out(ActionOutcome::NeedsApproval {
                approval_ref: "A".into(),
            }),
            Behave::Out(ActionOutcome::NeedsApproval {
                approval_ref: "B".into(),
            }),
        ],
    );
    let stuck = f.start(&wf, json!({})).await;
    f.tick().await;
    f.svc.approve(stuck, "owner", None).await.unwrap();
    f.tick().await;
    assert_eq!(f.status(stuck).await, RunStatus::Failed);
}

#[tokio::test]
async fn run_listing_filters_paging_and_statistics() {
    let f = Fx::new().await;
    let a = f.create(manual("A", vec![echo("work", json!({}))])).await;
    let b = f
        .create(manual(
            "B",
            vec![
                Step::new("pause", StepKind::Delay { seconds: 100 }).then("work"),
                echo("work", json!({})),
            ],
        ))
        .await;

    f.exec.script(
        "work",
        vec![
            ok(json!({})),
            fail("no", false),
            Behave::Out(ActionOutcome::NothingToReport),
        ],
    );
    let mut ids = Vec::new();
    for _ in 0..3 {
        ids.push(f.start(&a, json!({})).await);
        f.tick().await;
        f.advance(Duration::minutes(1));
    }
    let slow = f.start(&b, json!({})).await;
    f.tick().await;
    f.advance(Duration::seconds(100));
    f.tick().await;
    let waiting = f.start(&b, json!({})).await;
    f.tick().await;

    let all = f.svc.list_runs(&RunFilter::default()).await.unwrap();
    assert_eq!(all.total, 5);
    assert_eq!(
        all.items.iter().map(|r| r.id).collect::<Vec<_>>(),
        [waiting, slow, ids[2], ids[1], ids[0]],
        "newest first"
    );

    let page = f
        .svc
        .list_runs(&RunFilter {
            limit: 2,
            offset: 1,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(
        (
            page.total,
            page.items.iter().map(|r| r.id).collect::<Vec<_>>()
        ),
        (5, vec![slow, ids[2]])
    );

    let of_a = f
        .svc
        .list_runs(&RunFilter {
            workflow: Some(a.id),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(of_a.total, 3);
    let failed = f
        .svc
        .list_runs(&RunFilter {
            statuses: vec![RunStatus::Failed, RunStatus::Sleeping],
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(
        failed.items.iter().map(|r| r.id).collect::<Vec<_>>(),
        [waiting, ids[1]]
    );
    let recent = f
        .svc
        .list_runs(&RunFilter {
            since: Some(utc(START) + Duration::minutes(2)),
            until: Some(utc(START) + Duration::minutes(4)),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(
        recent.items.iter().map(|r| r.id).collect::<Vec<_>>(),
        [slow, ids[2]]
    );
    assert_eq!(
        f.svc
            .list_runs(&RunFilter {
                trigger: Some(TriggerKind::Webhook),
                ..Default::default()
            })
            .await
            .unwrap()
            .total,
        0
    );
    assert_eq!(
        f.svc
            .list_runs(&RunFilter {
                trigger: Some(TriggerKind::Manual),
                ..Default::default()
            })
            .await
            .unwrap()
            .total,
        5
    );

    let stats_a = f.svc.stats(a.id).await.unwrap();
    assert_eq!(stats_a.total, 3);
    assert_eq!(stats_a.by_status[&RunStatus::Succeeded], 1);
    assert_eq!(stats_a.by_status[&RunStatus::Failed], 1);
    assert_eq!(stats_a.by_status[&RunStatus::SucceededSilently], 1);
    assert_eq!(stats_a.by_status[&RunStatus::Cancelled], 0);
    assert_eq!(stats_a.last_status, Some(RunStatus::SucceededSilently));
    assert_eq!(stats_a.last_run_at, Some(utc(START) + Duration::minutes(2)));
    assert!(
        stats_a.average_duration_ms.unwrap().abs() < 1.0,
        "instant runs on a frozen clock"
    );

    let stats_b = f.svc.stats(b.id).await.unwrap();
    assert_eq!(
        (
            stats_b.total,
            stats_b.by_status[&RunStatus::Succeeded],
            stats_b.by_status[&RunStatus::Sleeping]
        ),
        (2, 1, 1)
    );
    let avg = stats_b.average_duration_ms.unwrap();
    assert!(
        (avg - 100_000.0).abs() < 5.0,
        "one finished run took 100 s, got {avg} ms"
    );
    assert_eq!(stats_b.last_status, Some(RunStatus::Sleeping));

    let empty = f.svc.stats(WorkflowId::new()).await.unwrap();
    assert_eq!(
        (empty.total, empty.average_duration_ms, empty.last_run_at),
        (0, None, None)
    );
}
