//! Event triggers: matching, exactly-once per event, loop protection, rate
//! caps, signals, and steps that wait for events.

use super::*;

fn on_events(name: &str, kinds: Vec<EventKind>, filter: &str) -> WorkflowSpec {
    let mut spec = manual(
        name,
        vec![echo(
            "react",
            json!({"task": "{{ payload.task_id? }}", "event": "{{ trigger.event.kind }}"}),
        )],
    );
    spec.trigger = Trigger::Event {
        kinds,
        topics: vec![],
        filter: filter.into(),
    };
    spec
}

#[tokio::test]
async fn events_start_matching_workflows_only() {
    let f = Fx::new().await;
    let urgent = f
        .create(on_events(
            "Urgent tasks",
            vec![EventKind::TaskCreated, EventKind::TaskUpdated],
            r#"payload.priority == "high" and event.kind == "task_created""#,
        ))
        .await;
    let any_task = f
        .create(on_events("Any task", vec![EventKind::TaskCreated], ""))
        .await;
    let hires = f
        .create(on_events("Hires", vec![EventKind::EmployeeHired], ""))
        .await;
    let disabled = f
        .create(on_events("Disabled", vec![EventKind::TaskCreated], ""))
        .await;
    f.svc.disable(disabled.id).await.unwrap();

    let low = f
        .svc
        .on_event(&f.event(
            EventKind::TaskCreated,
            json!({"task_id": "T-1", "priority": "low"}),
        ))
        .await
        .unwrap();
    assert_eq!(
        low.started.iter().map(|(w, _)| *w).collect::<Vec<_>>(),
        [any_task.id]
    );
    assert!(low.skipped.is_empty() && low.errors.is_empty());

    let high = f
        .svc
        .on_event(&f.event(
            EventKind::TaskCreated,
            json!({"task_id": "T-2", "priority": "high"}),
        ))
        .await
        .unwrap();
    // Workflows are considered in name order.
    assert_eq!(
        high.started.iter().map(|(w, _)| *w).collect::<Vec<_>>(),
        [any_task.id, urgent.id]
    );

    // Right priority, wrong kind for the filter.
    let updated = f
        .svc
        .on_event(&f.event(
            EventKind::TaskUpdated,
            json!({"task_id": "T-2", "priority": "high"}),
        ))
        .await
        .unwrap();
    assert!(updated.started.is_empty());
    // Nobody listens for this one.
    assert_eq!(
        f.svc
            .on_event(&f.event(EventKind::CompanyCreated, json!({})))
            .await
            .unwrap(),
        EventDispatch::default()
    );

    f.tick().await;
    assert_eq!(f.runs_of(&urgent).await.len(), 1);
    assert_eq!(f.runs_of(&any_task).await.len(), 2);
    assert!(f.runs_of(&hires).await.is_empty() && f.runs_of(&disabled).await.is_empty());

    let run = &f.runs_of(&urgent).await[0];
    assert_eq!(run.trigger.kind, TriggerKind::Event);
    assert_eq!(
        run.trigger.payload,
        json!({"task_id": "T-2", "priority": "high"})
    );
    assert_eq!(run.trigger.event.as_ref().unwrap()["kind"], "task_created");
    let call = f
        .exec
        .calls()
        .into_iter()
        .find(|c| c.ctx.run_id == run.id)
        .unwrap();
    assert_eq!(call.params, json!({"task": "T-2", "event": "task_created"}));
    assert!(call.ctx.unprompted);
}

#[tokio::test]
async fn an_event_triggers_a_workflow_at_most_once_even_across_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("automation.db");
    let f = Fx::open(&path, Parts::new()).await;
    let wf = f
        .create(on_events("Once", vec![EventKind::TaskCreated], ""))
        .await;
    let other = f
        .create(on_events("Other", vec![EventKind::TaskCreated], ""))
        .await;
    let event = f.event(EventKind::TaskCreated, json!({"task_id": "T-1"}));

    assert_eq!(f.svc.on_event(&event).await.unwrap().started.len(), 2);
    // Delivered again (a replay after lag, a retry, a second subscriber...).
    let again = f.svc.on_event(&event).await.unwrap();
    assert!(again.started.is_empty());
    assert_eq!(
        again.skipped,
        vec![
            (wf.id, SkipReason::Duplicate),
            (other.id, SkipReason::Duplicate)
        ]
    );

    // And again after a restart: the memory of it is in the database.
    let f = f.restart(&path).await;
    assert!(f.svc.on_event(&event).await.unwrap().started.is_empty());
    f.tick().await;
    assert_eq!(f.runs_of(&wf).await.len(), 1);
    assert_eq!(f.exec.count(), 2);

    // A different event is, of course, a different matter.
    assert_eq!(
        f.svc
            .on_event(&f.event(EventKind::TaskCreated, json!({"task_id": "T-2"})))
            .await
            .unwrap()
            .started
            .len(),
        2
    );

    // Pruning only forgets what is older than the retention period.
    assert_eq!(f.svc.prune().await.unwrap(), 0);
    f.advance(Duration::days(31));
    assert_eq!(f.svc.prune().await.unwrap(), 4);
    f.db.close().await;
}

/// Feed every engine event back in, the way the application's bus loop does,
/// until the system is quiet.
async fn pump(f: &Fx, bus: &mut tokio::sync::broadcast::Receiver<Event>) -> Vec<EventDispatch> {
    let mut dispatches = Vec::new();
    for _ in 0..20 {
        let events = drain(bus);
        if events.is_empty() {
            return dispatches;
        }
        for e in events {
            dispatches.push(f.svc.on_event(&e).await.unwrap());
        }
        f.tick().await;
    }
    panic!("the engine never went quiet: an event loop");
}

#[tokio::test]
async fn a_workflow_is_never_retriggered_by_its_own_events() {
    let f = Fx::new().await;
    // Listens to workflow completions and task creations: a loop waiting to happen.
    let watcher = f
        .create(on_events(
            "Watcher",
            vec![
                EventKind::WorkflowCompleted,
                EventKind::WorkflowTriggered,
                EventKind::TaskCreated,
            ],
            "",
        ))
        .await;
    let plain = f
        .create(manual("Plain", vec![echo("work", json!({}))]))
        .await;

    let mut bus = f.bus.subscribe();

    // 1. Another workflow's events trigger the watcher: once for "triggered", once for "completed".
    let plain_run = f.start(&plain, json!({})).await;
    f.tick().await;
    let dispatches = pump(&f, &mut bus).await;
    let watcher_runs = f.runs_of(&watcher).await;
    assert_eq!(
        watcher_runs.len(),
        2,
        "one per event of the other workflow, and none for its own"
    );
    assert!(
        watcher_runs
            .iter()
            .all(|r| r.trigger.payload["workflow_run_id"] == json!(plain_run))
    );
    let own: usize = dispatches
        .iter()
        .flat_map(|d| &d.skipped)
        .filter(|(w, r)| *w == watcher.id && *r == SkipReason::OwnEvent)
        .count();
    assert_eq!(
        own, 4,
        "its own triggered+completed events, for both of its runs, were recognised and ignored"
    );
    assert!(watcher_runs.iter().all(|r| r.status.is_terminal()));

    // 2. An application event caused by the watcher's own action carries its run id.
    let watcher_run = watcher_runs[0].id;
    let caused = f.event(
        EventKind::TaskCreated,
        json!({"task_id": "T-9", "source": {"automation": {"run": watcher_run}}}),
    );
    let d = f.svc.on_event(&caused).await.unwrap();
    assert_eq!(d.skipped, vec![(watcher.id, SkipReason::OwnEvent)]);
    assert!(d.started.is_empty());

    // The same event without the run id is an ordinary trigger.
    let d = f
        .svc
        .on_event(&f.event(
            EventKind::TaskCreated,
            json!({"task_id": "T-10", "other_uuid": WorkflowRunId::new()}),
        ))
        .await
        .unwrap();
    assert_eq!(d.started.len(), 1);
}

#[tokio::test]
async fn event_triggers_are_rate_capped() {
    let f = Fx::with_config(|c| c.default_max_runs_per_hour = Some(3)).await;
    let default_cap = f
        .create(on_events("Default cap", vec![EventKind::TaskCreated], ""))
        .await;
    let mut own = on_events("Own cap", vec![EventKind::TaskCreated], "");
    own.max_runs_per_hour = Some(1);
    let own_cap = f.create(own).await;

    let mut started = (0, 0);
    let mut limited = Vec::new();
    for i in 0..5 {
        let d = f
            .svc
            .on_event(&f.event(EventKind::TaskCreated, json!({"task_id": i})))
            .await
            .unwrap();
        started.0 += d
            .started
            .iter()
            .filter(|(w, _)| *w == default_cap.id)
            .count();
        started.1 += d.started.iter().filter(|(w, _)| *w == own_cap.id).count();
        limited.extend(d.skipped);
    }
    assert_eq!(
        started,
        (3, 1),
        "an event storm cannot start more than the cap"
    );
    assert_eq!(
        limited
            .iter()
            .filter(|(_, r)| matches!(r, SkipReason::RateLimited { .. }))
            .count(),
        2 + 4
    );
    assert!(limited.contains(&(
        own_cap.id,
        SkipReason::RateLimited {
            per: "hour".into(),
            limit: 1
        }
    )));

    f.advance(Duration::minutes(61));
    assert_eq!(
        f.svc
            .on_event(&f.event(EventKind::TaskCreated, json!({})))
            .await
            .unwrap()
            .started
            .len(),
        2
    );
}

#[tokio::test]
async fn signals_route_things_that_have_no_event_kind() {
    let f = Fx::new().await;
    let mut spec = manual(
        "Issue to task",
        vec![echo(
            "create",
            json!({"title": "{{ payload.issue.title }}", "topic": "{{ trigger.event.topic }}"}),
        )],
    );
    spec.trigger = Trigger::Event {
        kinds: vec![],
        topics: vec!["github.issue.opened".into()],
        filter: r#"not (payload.issue.labels contains "wontfix")"#.into(),
    };
    let wf = f.create(spec).await;

    let opened = Signal::new(
        "github.issue.opened",
        json!({"issue": {"title": "Crash", "labels": ["bug"]}}),
    )
    .with_id("delivery-1");
    assert_eq!(f.svc.on_signal(&opened).await.unwrap().started.len(), 1);
    // GitHub redelivers: same id, no second run.
    assert_eq!(
        f.svc.on_signal(&opened).await.unwrap().skipped,
        vec![(wf.id, SkipReason::Duplicate)]
    );
    // Filtered out, and a different topic.
    let wontfix = Signal::new(
        "github.issue.opened",
        json!({"issue": {"title": "Meh", "labels": ["wontfix"]}}),
    );
    assert_eq!(
        f.svc.on_signal(&wontfix).await.unwrap(),
        EventDispatch::default()
    );
    assert_eq!(
        f.svc
            .on_signal(&Signal::new("github.issue.closed", json!({})))
            .await
            .unwrap(),
        EventDispatch::default()
    );

    f.tick().await;
    assert_eq!(
        f.exec.calls()[0].params,
        json!({"title": "Crash", "topic": "github.issue.opened"})
    );
    assert_eq!(f.runs_of(&wf).await.len(), 1);
}

fn waiter(on_timeout: Option<&str>) -> WorkflowSpec {
    manual(
        "Delegate and wait",
        vec![
            echo("start-agent", json!({})).then("wait"),
            Step::new(
                "wait",
                StepKind::WaitForEvent {
                    kinds: vec![EventKind::AgentCompleted],
                    topics: vec!["agent.finished".into()],
                    filter: "event.payload.agent_run == steps.start-agent.output.agent_run".into(),
                    timeout_secs: 900,
                    on_timeout: on_timeout.map(str::to_string),
                },
            )
            .then("report"),
            echo(
                "report",
                json!({"result": "{{ steps.wait.output.payload.result }}"}),
            ),
            echo("escalate", json!({})),
        ],
    )
}

#[tokio::test]
async fn a_run_can_wait_for_a_matching_event() {
    let f = Fx::new().await;
    let wf = f.create(waiter(None)).await;
    f.exec.script(
        "start-agent",
        vec![
            ok(json!({"agent_run": "AR-1"})),
            ok(json!({"agent_run": "AR-2"})),
        ],
    );
    let first = f.start(&wf, json!({})).await;
    let second = f.start(&wf, json!({})).await;
    f.tick().await;
    let r = f.run(first).await;
    assert_eq!(
        (r.status, r.current_step.as_deref(), r.wake_at),
        (
            RunStatus::WaitingEvent,
            Some("wait"),
            Some(f.now() + Duration::seconds(900))
        )
    );

    // Wrong kind, and right kind for somebody else's agent: still waiting.
    assert!(
        f.svc
            .on_event(&f.event(EventKind::AgentFailed, json!({"agent_run": "AR-1"})))
            .await
            .unwrap()
            .resumed
            .is_empty()
    );
    assert!(
        f.svc
            .on_event(&f.event(EventKind::AgentCompleted, json!({"agent_run": "AR-0"})))
            .await
            .unwrap()
            .resumed
            .is_empty()
    );

    // The second run's agent finishes first; only that run continues.
    f.advance(Duration::minutes(5));
    let d = f
        .svc
        .on_event(&f.event(
            EventKind::AgentCompleted,
            json!({"agent_run": "AR-2", "result": "42"}),
        ))
        .await
        .unwrap();
    assert_eq!(d.resumed, vec![second]);
    f.tick().await;
    assert_eq!(
        (f.status(first).await, f.status(second).await),
        (RunStatus::WaitingEvent, RunStatus::Succeeded)
    );
    assert_eq!(f.exec.of("report")[0].params, json!({"result": "42"}));
    let wait = f.step(second, "wait").await;
    assert_eq!(wait.status, StepStatus::Succeeded);
    assert_eq!(wait.output.unwrap()["payload"]["agent_run"], "AR-2");

    // The first is released by a signal on the topic it also listens to.
    let d = f
        .svc
        .on_signal(&Signal::new(
            "agent.finished",
            json!({"agent_run": "AR-1", "result": "ok"}),
        ))
        .await
        .unwrap();
    assert_eq!(d.resumed, vec![first]);
    f.tick().await;
    assert_eq!(f.status(first).await, RunStatus::Succeeded);
    // A late duplicate finds nobody waiting.
    assert!(
        f.svc
            .on_event(&f.event(EventKind::AgentCompleted, json!({"agent_run": "AR-1"})))
            .await
            .unwrap()
            .resumed
            .is_empty()
    );
}

#[tokio::test]
async fn waiting_for_an_event_times_out() {
    let f = Fx::new().await;
    let strict = f.create(waiter(None)).await;
    let lenient = f.create(waiter(Some("escalate"))).await;
    let a = f.start(&strict, json!({})).await;
    let b = f.start(&lenient, json!({})).await;
    f.tick().await;

    f.advance(Duration::seconds(899));
    f.tick().await;
    assert_eq!(
        (f.status(a).await, f.status(b).await),
        (RunStatus::WaitingEvent, RunStatus::WaitingEvent)
    );
    f.advance(Duration::seconds(1));
    f.tick().await;

    let failed = f.run(a).await;
    assert_eq!(
        (failed.status, failed.error.as_deref()),
        (
            RunStatus::Failed,
            Some("step 'wait' timed out waiting for an event")
        )
    );
    assert_eq!(f.status(b).await, RunStatus::Succeeded);
    assert_eq!(
        f.exec
            .calls()
            .into_iter()
            .filter(|c| c.ctx.run_id == b)
            .map(|c| c.ctx.step_id)
            .collect::<Vec<_>>(),
        ["start-agent", "escalate"]
    );
    assert_eq!(f.step(b, "wait").await.status, StepStatus::TimedOut);
}

#[tokio::test]
async fn an_event_that_arrived_just_before_the_wait_began_is_not_lost() {
    let f = Fx::new().await;
    let wf = f.create(waiter(None)).await;
    // An older completion with the same id that must not be mistaken for ours.
    f.db.events()
        .append(&f.event(
            EventKind::AgentCompleted,
            json!({"agent_run": "AR-1", "result": "stale"}),
        ))
        .await
        .unwrap();

    // The agent finishes while the action that started it is still returning:
    // the application has logged the event, but no step is waiting yet.
    f.advance(Duration::minutes(1));
    f.db.events()
        .append(&f.event(
            EventKind::AgentCompleted,
            json!({"agent_run": "AR-1", "result": "fresh"}),
        ))
        .await
        .unwrap();
    f.exec
        .script("start-agent", vec![ok(json!({"agent_run": "AR-1"}))]);
    let run = f.start(&wf, json!({})).await;
    f.tick().await;

    assert_eq!(
        f.status(run).await,
        RunStatus::Succeeded,
        "the wait step found the event in the log and did not block"
    );
    assert_eq!(
        f.exec.of("report")[0].params,
        json!({"result": "fresh"}),
        "and it took the one from this run's lifetime, not the stale one"
    );

    // With the lookback switched off the same situation waits (and would time out).
    let f = Fx::with_config(|c| c.event_lookback = 0).await;
    let wf = f.create(waiter(None)).await;
    f.db.events()
        .append(&f.event(EventKind::AgentCompleted, json!({"agent_run": "AR-1"})))
        .await
        .unwrap();
    f.exec
        .script("start-agent", vec![ok(json!({"agent_run": "AR-1"}))]);
    let run = f.start(&wf, json!({})).await;
    f.tick().await;
    assert_eq!(f.status(run).await, RunStatus::WaitingEvent);
}

#[tokio::test]
async fn a_signal_for_one_workflow_reaches_no_other() {
    let f = Fx::new().await;
    let on = |name: &str, topic: &str| {
        let mut spec = on_events(name, vec![], "");
        spec.trigger = Trigger::Event {
            kinds: vec![],
            topics: vec![topic.into()],
            filter: "".into(),
        };
        spec
    };
    let mine = f.create(on("Mine", "repo.issue")).await;
    let twin = f.create(on("Twin", "repo.issue")).await;
    let other = f.create(on("Other", "repo.label")).await;
    let signal = Signal::new("repo.issue", json!({"number": 7})).with_id("7");

    let first = f.svc.on_signal_for(mine.id, &signal).await.unwrap();
    assert_eq!(first.run().unwrap().workflow_id, mine.id);
    assert_eq!(
        f.svc.on_signal_for(mine.id, &signal).await.unwrap(),
        TriggerOutcome::Skipped(SkipReason::Duplicate)
    );
    assert!(f.svc.on_signal_for(other.id, &signal).await.is_err());
    assert_eq!(f.svc.stats(twin.id).await.unwrap().total, 0);

    f.svc.disable(twin.id).await.unwrap();
    assert_eq!(
        f.svc.on_signal_for(twin.id, &signal).await.unwrap(),
        TriggerOutcome::Skipped(SkipReason::Disabled)
    );
}
