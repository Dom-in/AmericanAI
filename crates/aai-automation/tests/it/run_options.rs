//! The owner's run options: missed times, retries that count against the
//! daily caps and the cost limit, and "run after X succeeds".

use super::*;
use aai_automation::hooks::{START_AUTOMATION, hook_action_specs};
use aai_core::id::CompanyId;

fn daily(name: &str) -> WorkflowSpec {
    let mut spec = manual(name, vec![echo("work", json!({}))]);
    spec.trigger = Trigger::Schedule {
        schedule: Schedule::daily_at("12:00"),
    };
    spec
}

/// Link with everything else left as it is. Time moves on a little, so
/// "after the link was made" is not the same instant.
async fn follow(f: &Fx, wf: &Workflow, after: Option<&Workflow>) -> AutomationResult<Workflow> {
    let mut options = f.svc.run_options(wf.id).await?;
    options.run_after = after.map(|a| a.id);
    let saved = f.svc.set_run_options(wf.id, &options).await;
    f.advance(Duration::seconds(1));
    saved
}

fn refused(result: AutomationResult<Workflow>) -> String {
    match result {
        Err(AutomationError::BadInput(m)) => m,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

// -- run after ----------------------------------------------------------------

#[tokio::test]
async fn a_success_starts_the_follower_once_and_its_own_schedule_rests() {
    let f = Fx::new().await;
    let a = f
        .create(manual("Collect", vec![echo("a", json!({}))]))
        .await;
    let b = f.create(daily("Summarise")).await;
    follow(&f, &b, Some(&a)).await.unwrap();
    assert_eq!(
        f.svc.next_due().await.unwrap(),
        None,
        "no schedule of its own"
    );

    f.clock.set(utc("2026-12-17T12:00:00Z"));
    assert!(f.tick().await.fired.is_empty());

    let source = f.start(&a, json!({})).await;
    let report = f.tick().await;
    assert_eq!(report.fired.len(), 1);
    let run = f.run(report.fired[0].1).await;
    assert_eq!(run.workflow_id, b.id);
    assert_eq!(run.status, RunStatus::Succeeded);
    assert_eq!(run.trigger.kind, TriggerKind::Event);
    assert_eq!(run.trigger.payload["started_by_run"], json!(source));
    assert_eq!(f.exec.order(), ["a", "work"]);
    let ctx = f.exec.of("work").remove(0).ctx;
    assert!(
        ctx.unprompted,
        "a person started the first one, not this one"
    );
    f.tick().await;
    assert_eq!(f.runs_of(&b).await.len(), 1);

    // Its own schedule again, from now on.
    follow(&f, &b, None).await.unwrap();
    assert_eq!(
        f.svc.next_due().await.unwrap(),
        Some(utc("2026-12-18T12:00:00Z"))
    );
}

#[tokio::test]
async fn only_a_real_success_starts_the_follower() {
    let f = Fx::new().await;
    let a = f
        .create(manual("Collect", vec![echo("a", json!({}))]))
        .await;
    let b = f
        .create(manual("Summarise", vec![echo("b", json!({}))]))
        .await;
    follow(&f, &b, Some(&a)).await.unwrap();
    f.exec.script(
        "a",
        vec![
            fail("no", false),
            Behave::Out(ActionOutcome::NothingToReport),
        ],
    );
    for expected in [RunStatus::Failed, RunStatus::SucceededSilently] {
        let run = f.start(&a, json!({})).await;
        f.tick().await;
        assert_eq!(f.status(run).await, expected);
    }
    assert!(f.runs_of(&b).await.is_empty());
}

#[tokio::test]
async fn a_success_survives_a_restart_and_the_emergency_stop() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("automation.db");
    let f = Fx::open(&path, Parts::new()).await;
    let a = f
        .create(manual("Collect", vec![echo("a", json!({}))]))
        .await;
    let b = f
        .create(manual("Summarise", vec![echo("b", json!({}))]))
        .await;
    follow(&f, &b, Some(&a)).await.unwrap();
    let source = f.start(&a, json!({})).await;
    // Finished, but the app stops before the next scheduler pass.
    f.svc.drive(source).await.unwrap();
    let f = f.restart(&path).await;

    f.estop.store(true, Ordering::SeqCst);
    f.tick().await;
    assert!(f.runs_of(&b).await.is_empty(), "the stop holds it");
    f.estop.store(false, Ordering::SeqCst);
    assert_eq!(f.tick().await.fired.len(), 1);
    f.tick().await;
    assert_eq!(f.runs_of(&b).await.len(), 1);
    f.db.close().await;
}

#[tokio::test]
async fn old_successes_and_those_while_switched_off_start_nothing() {
    let f = Fx::new().await;
    let a = f
        .create(manual("Collect", vec![echo("a", json!({}))]))
        .await;
    let b = f
        .create(manual("Summarise", vec![echo("b", json!({}))]))
        .await;
    f.start(&a, json!({})).await;
    f.tick().await;
    f.advance(Duration::seconds(1));
    follow(&f, &b, Some(&a)).await.unwrap();
    assert!(f.tick().await.fired.is_empty(), "before the link was made");

    f.svc.disable(b.id).await.unwrap();
    f.start(&a, json!({})).await;
    f.tick().await;
    f.advance(Duration::seconds(1));
    f.svc.enable(b.id).await.unwrap();
    assert!(f.tick().await.fired.is_empty(), "while it was switched off");
    f.advance(Duration::seconds(1));

    let late = f.start(&a, json!({})).await;
    f.svc.drive(late).await.unwrap();
    f.advance(Duration::hours(25));
    assert!(f.tick().await.fired.is_empty(), "more than a day ago");
    assert!(f.runs_of(&b).await.is_empty());
}

#[tokio::test]
async fn a_follower_keeps_its_own_daily_cap() {
    let f = Fx::new().await;
    let a = f
        .create(manual("Collect", vec![echo("a", json!({}))]))
        .await;
    let mut spec = manual("Summarise", vec![echo("b", json!({}))]);
    spec.max_model_runs_per_day = Some(1);
    let b = f.create(spec).await;
    follow(&f, &b, Some(&a)).await.unwrap();
    f.start(&a, json!({})).await;
    assert_eq!(f.tick().await.fired.len(), 1);
    f.advance(Duration::seconds(1));
    f.start(&a, json!({})).await;
    let report = f.tick().await;
    assert!(report.fired.is_empty());
    assert_eq!(report.held.len(), 1);
    assert!(f.tick().await.held.is_empty(), "told once, not every pass");
    // The next day it does not catch up on the one it was refused.
    f.clock.set(utc("2026-12-18T00:00:01Z"));
    assert!(f.tick().await.fired.is_empty());
}

#[tokio::test]
async fn circles_long_chains_and_other_companies_are_refused_and_change_nothing() {
    let mut parts = Parts::new();
    for spec in hook_action_specs() {
        parts.catalog.register(spec);
    }
    parts.config = EngineConfig::default();
    let f = Fx::with(parts).await;
    let a = f.create(daily("A")).await;
    let b = f.create(daily("B")).await;
    let c = f.create(daily("C")).await;
    let d = f.create(daily("D")).await;
    follow(&f, &b, Some(&a)).await.unwrap();
    follow(&f, &c, Some(&b)).await.unwrap();

    assert!(refused(follow(&f, &a, Some(&a)).await).contains("circle"));
    assert!(refused(follow(&f, &a, Some(&c)).await).contains("circle"));
    assert!(refused(follow(&f, &d, Some(&c)).await).contains("at most 3"));
    assert_eq!(f.svc.run_after(a.id).await.unwrap(), None);

    // A step that starts another automation is a link as well.
    let starter = f
        .create(manual(
            "Starter",
            vec![Step::action(
                "act",
                START_AUTOMATION,
                json!({"workflow_id": d.id}),
            )],
        ))
        .await;
    assert!(refused(follow(&f, &starter, Some(&d)).await).contains("circle"));

    // A refused link leaves the other choices unsaved too.
    let mut options = f.svc.run_options(a.id).await.unwrap();
    options.run_after = Some(c.id);
    options.missed = Some(MissedRunPolicy::Skip);
    assert!(f.svc.set_run_options(a.id, &options).await.is_err());
    assert_eq!(f.svc.get(a.id).await.unwrap(), a);

    let company = CompanyId::new();
    sqlx::query("INSERT INTO companies (id, name, created_at, updated_at) VALUES (?, 'S', ?, ?)")
        .bind(company.to_string())
        .bind(aai_storage::ts(f.now()))
        .bind(aai_storage::ts(f.now()))
        .execute(f.db.pool())
        .await
        .unwrap();
    let mut spec = daily("Theirs");
    spec.company = Some(company);
    let theirs = f.create(spec).await;
    assert!(refused(follow(&f, &theirs, Some(&d)).await).contains("same company"));
}

// -- missed times and retries ---------------------------------------------------

#[tokio::test]
async fn missed_times_and_retries_are_saved_and_used() {
    let f = Fx::new().await;
    let mut spec = daily("Report");
    // The owner's choice replaces a step's own setting.
    spec.steps[0] = echo("work", json!({})).with_retry(RetryPolicy::none());
    let wf = f.create(spec).await;
    let before = f.svc.run_options(wf.id).await.unwrap();
    assert_eq!(
        (before.missed, before.retries),
        (Some(MissedRunPolicy::RunOnce), 0)
    );

    let options = RunOptions {
        missed: Some(MissedRunPolicy::Skip),
        retries: 2,
        first_wait_secs: 60,
        run_after: None,
    };
    f.svc.set_run_options(wf.id, &options).await.unwrap();
    assert_eq!(f.svc.run_options(wf.id).await.unwrap(), options);

    f.clock.set(utc("2026-12-17T15:00:00Z"));
    assert_eq!(f.tick().await.not_fired, vec![(wf.id, None)]);

    f.exec.script(
        "work",
        vec![fail("busy", true), fail("busy", true), fail("busy", true)],
    );
    f.clock.set(utc("2026-12-18T12:00:00Z"));
    let run = f.tick().await.fired[0].1;
    for (wait, calls) in [(90, 2), (180, 3)] {
        assert_eq!(f.status(run).await, RunStatus::Sleeping);
        f.advance(Duration::seconds(wait)); // at most 60 s and 120 s plus 20 %
        f.tick().await;
        assert_eq!(f.exec.count(), calls);
    }
    let run = f.run(run).await;
    assert_eq!(run.status, RunStatus::Failed);
    assert_eq!(run.error.as_deref(), Some("busy (after 3 attempts)"));

    for (retries, first_wait_secs) in [(6, 60), (1, 1), (1, 7_200)] {
        let bad = RunOptions {
            retries,
            first_wait_secs,
            ..options.clone()
        };
        refused(f.svc.set_run_options(wf.id, &bad).await);
    }
    assert_eq!(f.svc.run_options(wf.id).await.unwrap(), options);
}

#[tokio::test]
async fn each_retry_counts_against_the_daily_cap_and_stops_there() {
    let f = Fx::new().await;
    let mut spec = daily("Research");
    spec.retry = RetryPolicy {
        max_attempts: 5,
        jitter: 0.0,
        ..RetryPolicy::default()
    };
    spec.max_model_runs_per_day = Some(2);
    let wf = f.create(spec).await;
    f.exec
        .script("work", (0..5).map(|_| fail("busy", true)).collect());
    f.clock.set(utc("2026-12-17T12:00:00Z"));
    let run = f.tick().await.fired[0].1;
    for _ in 0..3 {
        f.advance(Duration::minutes(11));
        f.tick().await;
    }
    assert_eq!(f.exec.count(), 2, "one run and one retry fill a cap of 2");
    let run = f.run(run).await;
    assert_eq!(run.status, RunStatus::Failed);
    let error = run.error.unwrap();
    assert!(error.starts_with("busy"), "{error}");
    assert!(error.contains("daily limit of 2 model runs"), "{error}");
    let usage = f.svc.health(wf.id).await.unwrap().model_runs.unwrap();
    assert_eq!(usage.today, 2);
}

#[tokio::test]
async fn retries_add_up_against_the_cost_limit() {
    let f = Fx::new().await;
    let wf = f.create(daily("Research")).await;
    f.svc.set_cost_limit(wf.id, Some(5.0)).await.unwrap();
    f.cost.set(Ok(Some(3.0)));
    f.exec.script("work", vec![fail("busy", true)]);
    f.clock.set(utc("2026-12-17T12:00:00Z"));
    let run = f.tick().await.fired[0].1;
    f.advance(Duration::minutes(1));
    f.tick().await;
    assert_eq!(f.status(run).await, RunStatus::WaitingApproval);
    assert_eq!(f.exec.count(), 1, "$3 was within $5, a second try is not");
    let prompt = f.step(run, "work").await.approval.unwrap().prompt;
    assert!(prompt.contains("$6.00"), "{prompt}");

    f.svc.approve(run, "owner", None).await.unwrap();
    f.tick().await;
    assert_eq!(f.status(run).await, RunStatus::Succeeded);
    let usage = f.svc.health(wf.id).await.unwrap().model_runs.unwrap();
    assert_eq!(usage.today, 2, "the approved retry is counted as well");
}
