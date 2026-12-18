//! The scheduler: due times, no double fire, missed-run policies across
//! restarts, the calendar, and the background loop.

use super::*;

fn scheduled(name: &str, schedule: Schedule) -> WorkflowSpec {
    let mut spec = manual(
        name,
        vec![echo(
            "work",
            json!({"for": "{{ trigger.payload.scheduled_for }}", "catch_up": "{{ trigger.payload.catch_up }}"}),
        )],
    );
    spec.trigger = Trigger::Schedule { schedule };
    spec
}

#[tokio::test]
async fn a_schedule_fires_once_when_due_and_never_twice() {
    let f = Fx::new().await; // 10:00 on Thursday 17 December 2026
    let wf = f
        .create(scheduled("Daily", Schedule::daily_at("12:00")))
        .await;
    assert_eq!(
        f.svc.next_due().await.unwrap(),
        Some(utc("2026-12-17T12:00:00Z"))
    );

    // Before the time: nothing.
    f.clock.set(utc("2026-12-17T11:59:59Z"));
    let early = f.tick().await;
    assert!(early.fired.is_empty() && f.exec.count() == 0);

    // At the time: exactly one run, executed in the same tick.
    f.clock.set(utc("2026-12-17T12:00:00Z"));
    let on_time = f.tick().await;
    assert_eq!(on_time.fired.len(), 1);
    assert_eq!(on_time.fired[0].0, wf.id);
    let run = f.run(on_time.fired[0].1).await;
    assert_eq!(run.status, RunStatus::Succeeded);
    assert_eq!(run.trigger.kind, TriggerKind::Schedule);
    assert_eq!(run.trigger.payload["scheduled_for"], "2026-12-17T12:00:00Z");
    assert_eq!(run.trigger.payload["catch_up"], false);
    assert_eq!(
        f.exec.calls()[0].params,
        json!({"for": "2026-12-17T12:00:00Z", "catch_up": false})
    );
    assert!(
        f.exec.calls()[0].ctx.unprompted,
        "nobody asked for a scheduled run: mark its output"
    );

    // Ticking again, at the same instant or a little later, does not fire again.
    for seconds in [0, 1, 30, 3600] {
        f.clock
            .set(utc("2026-12-17T12:00:00Z") + Duration::seconds(seconds));
        assert!(f.tick().await.fired.is_empty());
    }
    assert_eq!(f.runs_of(&wf).await.len(), 1);
    assert_eq!(
        f.svc.next_due().await.unwrap(),
        Some(utc("2026-12-18T12:00:00Z"))
    );

    // Next day: once more.
    f.clock.set(utc("2026-12-18T12:00:20Z"));
    assert_eq!(f.tick().await.fired.len(), 1);
    assert_eq!(f.runs_of(&wf).await.len(), 2);
}

#[tokio::test]
async fn a_restart_neither_double_fires_nor_loses_the_cursor() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("automation.db");
    let f = Fx::open(&path, Parts::new()).await;
    let wf = f
        .create(scheduled("Hourly", Schedule::cron("0 * * * *")))
        .await;

    f.clock.set(utc("2026-12-17T11:00:05Z"));
    assert_eq!(f.tick().await.fired.len(), 1);

    // Restart within the same minute: the 11:00 occurrence is already taken.
    let f = f.restart(&path).await;
    f.svc.recover().await.unwrap();
    f.clock.set(utc("2026-12-17T11:00:40Z"));
    assert!(f.tick().await.fired.is_empty());
    assert_eq!(
        f.svc.next_due().await.unwrap(),
        Some(utc("2026-12-17T12:00:00Z")),
        "the cursor was persisted"
    );

    // Restart again and arrive on time for the next one.
    let f = f.restart(&path).await;
    f.clock.set(utc("2026-12-17T12:00:00Z"));
    assert_eq!(f.tick().await.fired.len(), 1);
    assert_eq!(f.runs_of(&wf).await.len(), 2);
    f.db.close().await;
}

#[tokio::test]
async fn missed_runs_policy_skip_forgets_the_backlog() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("automation.db");
    let f = Fx::open(&path, Parts::new()).await;
    let wf = f
        .create(scheduled(
            "Evening report",
            Schedule::daily_at("18:00").on_missed(MissedRunPolicy::Skip),
        ))
        .await;

    // The computer is off from Thursday morning until Monday 09:30: four 18:00s pass.
    let f = f.restart(&path).await;
    f.clock.set(utc("2026-12-21T09:30:00Z"));
    let report = f.tick().await;
    assert!(report.fired.is_empty());
    assert_eq!(report.not_fired, vec![(wf.id, None)]);
    assert!(f.runs_of(&wf).await.is_empty());
    assert_eq!(
        f.svc.next_due().await.unwrap(),
        Some(utc("2026-12-21T18:00:00Z")),
        "straight to the next future occurrence"
    );

    // And it fires normally from then on.
    f.clock.set(utc("2026-12-21T18:00:00Z"));
    assert_eq!(f.tick().await.fired.len(), 1);
    assert_eq!(f.runs_of(&wf).await.len(), 1);
    f.db.close().await;
}

#[tokio::test]
async fn missed_runs_policy_run_once_catches_up_exactly_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("automation.db");
    let f = Fx::open(&path, Parts::new()).await;
    let wf = f
        .create(scheduled(
            "Morning research",
            Schedule::daily_at("08:00").on_missed(MissedRunPolicy::RunOnce),
        ))
        .await;

    // Off from Thursday 10:00 until Monday 09:30: Fri, Sat, Sun and Mon 08:00 were missed.
    let f = f.restart(&path).await;
    f.clock.set(utc("2026-12-21T09:30:00Z"));
    let report = f.tick().await;
    assert_eq!(report.fired.len(), 1, "one catch-up run, not four");
    let run = f.run(report.fired[0].1).await;
    assert_eq!(run.trigger.payload["catch_up"], true);
    assert_eq!(run.trigger.payload["missed_occurrences"], 4);
    assert_eq!(
        run.trigger.payload["scheduled_for"], "2026-12-18T08:00:00Z",
        "it reports the occurrence it stands in for"
    );

    // No flood afterwards, however often we tick.
    for minutes in [1, 5, 60] {
        f.clock
            .set(utc("2026-12-21T09:30:00Z") + Duration::minutes(minutes));
        assert!(f.tick().await.fired.is_empty());
    }
    assert_eq!(f.runs_of(&wf).await.len(), 1);

    // Tuesday 08:00 is an ordinary, on-time run.
    f.clock.set(utc("2026-12-22T08:00:00Z"));
    let report = f.tick().await;
    assert_eq!(
        f.run(report.fired[0].1).await.trigger.payload["catch_up"],
        false
    );
    f.db.close().await;
}

#[tokio::test]
async fn a_slightly_late_tick_is_on_time_not_missed() {
    // Grace is 120 s by default: being 90 s late is normal scheduling jitter.
    let f = Fx::new().await;
    let wf = f
        .create(scheduled(
            "Daily",
            Schedule::daily_at("12:00").on_missed(MissedRunPolicy::Skip),
        ))
        .await;
    f.clock.set(utc("2026-12-17T12:01:30Z"));
    let report = f.tick().await;
    assert_eq!(report.fired.len(), 1);
    assert_eq!(
        f.run(report.fired[0].1).await.trigger.payload["catch_up"],
        false
    );

    // Three minutes late is past the grace period: with `skip`, it is dropped.
    f.clock.set(utc("2026-12-18T12:03:00Z"));
    let report = f.tick().await;
    assert_eq!(
        (report.fired.len(), report.not_fired.clone()),
        (0, vec![(wf.id, None)])
    );
}

#[tokio::test]
async fn disabled_schedules_do_not_fire_and_reenabling_starts_fresh() {
    let f = Fx::new().await;
    let wf = f
        .create(scheduled(
            "Daily",
            Schedule::daily_at("12:00").on_missed(MissedRunPolicy::RunOnce),
        ))
        .await;
    f.svc.disable(wf.id).await.unwrap();
    assert_eq!(f.svc.next_due().await.unwrap(), None);

    f.clock.set(utc("2026-12-19T12:00:00Z"));
    assert!(f.tick().await.fired.is_empty());

    // Enabled at 15:00 two days later: no catch-up for the time it was off.
    f.clock.set(utc("2026-12-19T15:00:00Z"));
    f.svc.enable(wf.id).await.unwrap();
    assert!(f.tick().await.fired.is_empty());
    assert_eq!(
        f.svc.next_due().await.unwrap(),
        Some(utc("2026-12-20T12:00:00Z"))
    );

    // Changing the schedule moves the cursor; other edits leave it alone.
    let mut spec = wf.spec.clone();
    spec.trigger = Trigger::Schedule {
        schedule: Schedule::daily_at("16:30"),
    };
    let v2 = f.svc.update(wf.id, spec.clone()).await.unwrap();
    assert_eq!(
        f.svc.next_due().await.unwrap(),
        Some(utc("2026-12-19T16:30:00Z"))
    );
    spec.description = "now with a description".into();
    f.clock.set(utc("2026-12-19T16:29:00Z"));
    assert_eq!(
        f.svc.update(wf.id, spec).await.unwrap().version,
        v2.version + 1
    );
    assert_eq!(
        f.svc.next_due().await.unwrap(),
        Some(utc("2026-12-19T16:30:00Z"))
    );

    // A workflow that stops being scheduled stops firing.
    let mut spec = f.svc.get(wf.id).await.unwrap().spec;
    spec.trigger = Trigger::Manual;
    f.svc.update(wf.id, spec).await.unwrap();
    f.clock.set(utc("2026-12-19T16:30:00Z"));
    assert!(f.tick().await.fired.is_empty());
    assert_eq!(f.svc.next_due().await.unwrap(), None);
}

#[tokio::test]
async fn an_occurrence_that_cannot_start_is_consumed_not_retried_forever() {
    let f = Fx::new().await;
    let mut spec = manual(
        "Slow hourly",
        vec![
            Step::new("pause", StepKind::Delay { seconds: 3 * 3600 }).then("work"),
            echo("work", json!({})),
        ],
    );
    spec.trigger = Trigger::Schedule {
        schedule: Schedule::cron("0 * * * *"),
    };
    spec.concurrency = ConcurrencyPolicy::SkipIfRunning;
    let wf = f.create(spec).await;

    f.clock.set(utc("2026-12-17T11:00:00Z"));
    assert_eq!(f.tick().await.fired.len(), 1);
    // 12:00 and 13:00 arrive while the 11:00 run is still sleeping.
    for hour in ["12", "13"] {
        f.clock.set(utc(&format!("2026-12-17T{hour}:00:00Z")));
        let report = f.tick().await;
        assert_eq!(
            report.not_fired,
            vec![(wf.id, Some(SkipReason::AlreadyRunning))]
        );
        assert!(
            f.tick().await.not_fired.is_empty(),
            "the skipped occurrence is not offered again"
        );
    }
    assert_eq!(f.runs_of(&wf).await.len(), 1);
    // 14:00: the first run wakes and finishes in the same tick the schedule fires.
    f.clock.set(utc("2026-12-17T14:00:00Z"));
    f.tick().await;
    f.clock.set(utc("2026-12-17T15:00:00Z"));
    f.tick().await;
    assert!(f.runs_of(&wf).await.len() >= 2);
}

#[tokio::test]
async fn emergency_stop_holds_schedules_and_the_missed_policy_applies_on_release() {
    let f = Fx::new().await;
    let once = f
        .create(scheduled(
            "Catch up",
            Schedule::daily_at("12:00").on_missed(MissedRunPolicy::RunOnce),
        ))
        .await;
    let skip = f
        .create(scheduled(
            "Skip",
            Schedule::daily_at("12:00").on_missed(MissedRunPolicy::Skip),
        ))
        .await;

    f.estop.store(true, Ordering::SeqCst);
    f.clock.set(utc("2026-12-17T12:00:00Z"));
    let report = f.tick().await;
    assert!(report.fired.is_empty() && report.not_fired.is_empty() && f.exec.count() == 0);

    f.estop.store(false, Ordering::SeqCst);
    f.clock.set(utc("2026-12-17T12:30:00Z"));
    let report = f.tick().await;
    assert_eq!(
        report.fired.iter().map(|(w, _)| *w).collect::<Vec<_>>(),
        [once.id]
    );
    assert_eq!(report.not_fired, vec![(skip.id, None)]);
}

#[tokio::test]
async fn upcoming_lists_fire_times_across_workflows_for_the_calendar() {
    let f = Fx::new().await;
    let morning = f
        .create(scheduled(
            "Morning",
            Schedule::new(ScheduleSpec::Weekdays {
                time: "09:00".into(),
            })
            .in_timezone("Europe/Warsaw"),
        ))
        .await;
    let evening = f
        .create(scheduled("Evening", Schedule::daily_at("18:00")))
        .await;
    let off = f
        .create(scheduled("Disabled", Schedule::daily_at("06:00")))
        .await;
    f.svc.disable(off.id).await.unwrap();
    f.create(manual("Not scheduled", vec![echo("work", json!({}))]))
        .await;

    // Thursday 17th 10:00Z to Monday 21st 10:00Z. Warsaw is UTC+1 in winter.
    let got = f
        .svc
        .upcoming(utc("2026-12-17T10:00:00Z"), utc("2026-12-21T10:00:00Z"))
        .await
        .unwrap();
    let rows: Vec<(String, String)> = got
        .iter()
        .map(|u| {
            (
                u.workflow_name.clone(),
                u.at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            )
        })
        .collect();
    let expect = |name: &str, at: &str| (name.to_string(), at.to_string());
    assert_eq!(
        rows,
        [
            expect("Evening", "2026-12-17T18:00:00Z"),
            expect("Morning", "2026-12-18T08:00:00Z"),
            expect("Evening", "2026-12-18T18:00:00Z"),
            expect("Evening", "2026-12-19T18:00:00Z"),
            expect("Evening", "2026-12-20T18:00:00Z"),
            expect("Morning", "2026-12-21T08:00:00Z"),
        ]
    );
    assert_eq!(got[1].workflow_id, morning.id);
    assert_eq!(got[0].workflow_id, evening.id);
    // The calendar is a pure read: nothing fired, no cursor moved.
    assert_eq!(
        f.svc.next_due().await.unwrap(),
        Some(utc("2026-12-17T18:00:00Z"))
    );
    assert!(
        f.svc
            .upcoming(utc("2026-12-17T10:00:00Z"), utc("2026-12-17T10:00:00Z"))
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn schedules_follow_local_time_across_a_daylight_saving_change() {
    // 09:00 in Warsaw is 08:00Z in winter and 07:00Z in summer (change: 29 March 2026).
    let parts = Parts::new();
    parts.clock.set(utc("2026-03-27T12:00:00Z"));
    let f = Fx::with(parts).await;
    let wf = f
        .create(scheduled(
            "Local morning",
            Schedule::daily_at("09:00").in_timezone("Europe/Warsaw"),
        ))
        .await;
    let mut fired_at = Vec::new();
    for expected in [
        "2026-03-28T08:00:00Z",
        "2026-03-29T07:00:00Z",
        "2026-03-30T07:00:00Z",
    ] {
        assert_eq!(f.svc.next_due().await.unwrap(), Some(utc(expected)));
        f.clock.set(utc(expected));
        let report = f.tick().await;
        assert_eq!(report.fired.len(), 1);
        fired_at.push(f.run(report.fired[0].1).await.created_at);
    }
    assert_eq!(f.runs_of(&wf).await.len(), 3);
    assert_eq!(
        fired_at[1] - fired_at[0],
        Duration::hours(23),
        "the day the clocks go forward is 23 hours long"
    );
}

#[tokio::test]
async fn the_background_loop_runs_work_reacts_to_events_and_shuts_down() {
    let f = Fx::with_config(|c| c.max_idle = std::time::Duration::from_millis(100)).await;
    let wf = f
        .create(manual("By hand", vec![echo("work", json!({}))]))
        .await;
    let mut on_task = manual(
        "On task",
        vec![echo("react", json!({"task": "{{ payload.task_id }}"}))],
    );
    on_task.trigger = Trigger::Event {
        kinds: vec![EventKind::TaskCreated],
        topics: vec![],
        filter: Condition::always(),
    };
    let on_task = f.create(on_task).await;
    let scheduled_wf = f
        .create(scheduled("Soon", Schedule::cron("* * * * *")))
        .await;

    let (stop, stopped) = tokio::sync::watch::channel(false);
    let looping = tokio::spawn({
        let svc = f.svc.clone();
        async move { svc.run_loop(stopped).await }
    });

    // A manual trigger is picked up without anyone calling tick.
    let run = f.start(&wf, json!({})).await;
    eventually("the manual run to finish", async || {
        f.status(run).await == RunStatus::Succeeded
    })
    .await;

    // An event published on the bus starts the event-triggered workflow.
    eventually("the loop to subscribe and react", async || {
        f.bus
            .publish(f.event(EventKind::TaskCreated, json!({"task_id": "T-1"})));
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        !f.runs_of(&on_task).await.is_empty()
    })
    .await;
    eventually("the event run to finish", async || {
        f.runs_of(&on_task)
            .await
            .iter()
            .all(|r| r.status == RunStatus::Succeeded)
    })
    .await;
    assert_eq!(f.exec.of("react")[0].params, json!({"task": "T-1"}));

    // Moving the clock past the next minute fires the schedule within one idle period.
    f.advance(Duration::minutes(1));
    eventually("the schedule to fire", async || {
        f.runs_of(&scheduled_wf)
            .await
            .iter()
            .any(|r| r.status == RunStatus::Succeeded)
    })
    .await;

    stop.send(true).unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), looping)
        .await
        .expect("the loop stops promptly")
        .unwrap()
        .unwrap();
}
