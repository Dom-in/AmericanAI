//! The task timeline.

use super::*;

#[tokio::test]
async fn the_timeline_is_assembled_from_real_records_only() {
    let mut fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let t = fx.task("Build API").await;
    let other = fx.task("Other task").await;
    let log = fx.db.events();
    let pause = || tokio::time::sleep(std::time::Duration::from_millis(3));

    fx.go(t.id, TaskStatus::Ready).await;
    fx.svc.claim(t.id, who).await.unwrap();
    // The application persists what the bus carries.
    for e in fx.drain() {
        log.append(&e).await.unwrap();
    }
    pause().await;

    // Agent runtime events, written by another subsystem straight to the log.
    let run = json!("run-7");
    let runtime = [
        (
            EventKind::AgentStarted,
            "Ada started work",
            json!({"task_id": t.id, "run_id": run, "employee_id": who}),
        ),
        (
            EventKind::AgentModelSwitched,
            "Switched to a larger model",
            json!({"task_id": t.id, "run_id": run, "to_model": "large"}),
        ),
        (
            EventKind::AgentHandover,
            "Handover report saved",
            json!({"task_id": t.id, "run_id": run, "actor": {"kind": "employee", "id": who}}),
        ),
        (
            EventKind::AgentResumed,
            "Resumed from handover",
            json!({"task_id": t.id, "run_id": run}),
        ),
        (
            EventKind::AgentCompleted,
            "Run finished",
            json!({"task_id": t.id, "run_id": run}),
        ),
    ];
    for (kind, summary, payload) in &runtime {
        log.append(&Event::new(*kind, *summary, payload.clone()))
            .await
            .unwrap();
        pause().await;
    }
    // Records that must not show up: another task's run, a payload without a
    // task, and a row whose payload is not even JSON.
    log.append(&Event::new(
        EventKind::AgentStarted,
        "someone else",
        json!({"task_id": other.id}),
    ))
    .await
    .unwrap();
    log.append(&Event::new(
        EventKind::SettingsChanged,
        "unrelated",
        serde_json::Value::Null,
    ))
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO events (id, kind, at, summary, payload)
         VALUES ('corrupt-row', 'agent_started', '2026-01-01T00:00:00.000000Z', 'corrupt', '{not json')",
    )
    .execute(fx.db.pool())
    .await
    .unwrap();

    fx.svc.complete(t.id, passing(0)).await.unwrap();
    for e in fx.drain() {
        log.append(&e).await.unwrap();
    }

    let timeline = fx.svc.task_timeline(t.id, 100).await.unwrap();
    let kinds: Vec<&str> = timeline.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(
        kinds,
        [
            "task_created",
            "status_changed", // backlog -> ready
            "status_changed", // ready -> in_progress (claimed)
            "task_assigned",
            "agent_started",
            "agent_model_switched",
            "agent_handover",
            "agent_resumed",
            "agent_completed",
            "status_changed", // in_progress -> completed
        ],
        "status events from the log are not listed twice"
    );
    assert!(timeline.windows(2).all(|w| w[0].at <= w[1].at));
    assert_eq!(timeline[0].source, TimelineSource::StatusHistory);
    assert_eq!(timeline[0].summary, "Created as backlog");
    assert_eq!(timeline[2].actor, Some(Actor::Employee(who)));
    assert_eq!(timeline[2].payload["cause"], "claimed");
    let started = &timeline[4];
    assert_eq!(started.source, TimelineSource::EventLog);
    assert_eq!(started.summary, "Ada started work");
    assert_eq!(started.payload["run_id"], "run-7");
    assert_eq!(
        started.actor, None,
        "no actor is guessed when none was recorded"
    );
    assert_eq!(timeline[6].actor, Some(Actor::Employee(who)));
    assert_eq!(timeline[9].summary, "in_progress -> completed");

    // The limit keeps the most recent entries, still in chronological order.
    let recent = fx.svc.task_timeline(t.id, 3).await.unwrap();
    let kinds: Vec<&str> = recent.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(
        kinds,
        ["agent_resumed", "agent_completed", "status_changed"]
    );
    assert!(fx.svc.task_timeline(t.id, 0).await.unwrap().is_empty());

    // A task with no run shows its own history and nothing invented.
    let quiet = fx.svc.task_timeline(other.id, 100).await.unwrap();
    let kinds: Vec<&str> = quiet.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(kinds, ["task_created", "agent_started"]);
    assert!(matches!(
        fx.svc.task_timeline(TaskId::new(), 10).await.unwrap_err(),
        TaskError::NotFound { .. }
    ));
}

#[tokio::test]
async fn the_timeline_names_employees_instead_of_ids() {
    let mut fx = Fx::new().await;
    let ada = fx.add_employee("Ada").await;
    let t = fx.task("Build API").await;
    let log = fx.db.events();

    fx.svc.assign(t.id, ada).await.unwrap();
    for e in fx.drain() {
        log.append(&e).await.unwrap();
    }
    // A record written before summaries carried names, and one naming an
    // employee who no longer exists.
    let gone = EmployeeId::new();
    for summary in [
        format!("Task \"Build API\" assigned to employee {ada}"),
        format!("Task \"Build API\" unassigned from employee {gone}"),
    ] {
        tokio::time::sleep(std::time::Duration::from_millis(3)).await;
        log.append(&Event::new(
            EventKind::TaskAssigned,
            summary,
            json!({"task_id": t.id, "assignee_id": ada}),
        ))
        .await
        .unwrap();
    }

    let timeline = fx.svc.task_timeline(t.id, 100).await.unwrap();
    let assigned: Vec<&str> = timeline
        .iter()
        .filter(|e| e.kind == "task_assigned")
        .map(|e| e.summary.as_str())
        .collect();
    let unknown = format!("Task \"Build API\" unassigned from employee {gone}");
    assert_eq!(
        assigned,
        [
            "Task \"Build API\" assigned to Ada",
            "Task \"Build API\" assigned to Ada",
            unknown.as_str(),
        ]
    );
    let first = timeline.iter().find(|e| e.kind == "task_assigned").unwrap();
    assert_eq!(
        first.payload["assignee_id"],
        json!(ada),
        "the record keeps the id"
    );
}
