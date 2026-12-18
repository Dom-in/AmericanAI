//! Paused work's dependency guard, and the origin of system actions.

use super::*;

#[tokio::test]
async fn paused_work_keeps_its_guard_against_unfinished_dependencies() {
    let fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let started = fx.task("started").await;
    fx.start(started.id, who).await;
    let unfinished = fx.task("unfinished").await;
    fx.svc
        .pause_tasks(PauseScope::Task(started.id), Actor::Owner, "hold")
        .await
        .unwrap();
    // Paused from InProgress still counts as started work.
    let err = fx
        .svc
        .add_dependency(started.id, unfinished.id)
        .await
        .unwrap_err();
    assert!(
        matches!(&err, TaskError::Conflict(m) if m.contains("already in_progress")),
        "{err}"
    );
    // The scheduler never proposes paused work: it only ever sees Ready tasks.
    let ready = fx.task("ready").await;
    fx.go(ready.id, TaskStatus::Ready).await;
    fx.svc
        .pause_tasks(PauseScope::Task(ready.id), Actor::Owner, "hold")
        .await
        .unwrap();
    let listed = fx
        .svc
        .list_tasks(&aai_tasks::TaskFilter::company(fx.company).with_status(TaskStatus::Ready))
        .await
        .unwrap();
    assert!(listed.is_empty());
}

#[tokio::test]
async fn system_actions_carry_their_origin_into_history_and_events() {
    let mut fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let automation = "0190a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b";
    let auto = fx
        .svc
        .acting_with_origin(Actor::System, Origin::automation(automation));
    assert_eq!(auto.actor(), Actor::System);
    assert_eq!(
        auto.origin().map(Origin::as_str),
        Some(format!("automation:{automation}").as_str())
    );

    let t = auto
        .create_task(fx.new_task("nightly report"))
        .await
        .unwrap();
    auto.update_task(
        t.id,
        aai_tasks::TaskPatch {
            title: Some("nightly report v2".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    auto.transition(t.id, Transition::to(TaskStatus::Ready))
        .await
        .unwrap();
    // A claim made through the automation's handle is the worker's, set in
    // motion by the automation.
    auto.claim(t.id, who).await.unwrap();
    // A plain handle records no origin.
    fx.svc
        .acting_as(Actor::Owner)
        .transition(t.id, Transition::to(TaskStatus::Paused))
        .await
        .unwrap();

    let origin = format!("automation:{automation}");
    let history = fx.svc.status_history_with_origin(t.id).await.unwrap();
    let seen: Vec<(TaskStatus, Actor, Option<&str>)> = history
        .iter()
        .map(|h| {
            (
                h.entry.to,
                h.entry.actor,
                h.origin.as_ref().map(Origin::as_str),
            )
        })
        .collect();
    assert_eq!(
        seen,
        vec![
            (TaskStatus::Backlog, Actor::System, Some(origin.as_str())),
            (TaskStatus::Ready, Actor::System, Some(origin.as_str())),
            (
                TaskStatus::InProgress,
                Actor::Employee(who),
                Some(origin.as_str())
            ),
            (TaskStatus::Paused, Actor::Owner, None),
        ]
    );
    // The plain history is unchanged in shape.
    assert_eq!(fx.svc.status_history(t.id).await.unwrap().len(), 4);
    // The timeline says where it came from.
    let timeline = fx.svc.task_timeline(t.id, 50).await.unwrap();
    let created = timeline.iter().find(|e| e.kind == "task_created").unwrap();
    assert_eq!(created.payload["origin"], origin.as_str());
    assert!(created.summary.contains(&origin), "{}", created.summary);

    // Event payloads carry it, so loop guards can recognise their own work.
    let events = fx.drain();
    let of = |kind: EventKind| {
        events
            .iter()
            .filter(|e| e.kind == kind)
            .map(|e| e.payload.get("origin").cloned())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        of(EventKind::TaskCreated),
        vec![Some(serde_json::json!(origin))]
    );
    assert_eq!(
        of(EventKind::TaskUpdated),
        vec![Some(serde_json::json!(origin))]
    );
    let changes = of(EventKind::TaskStatusChanged);
    assert_eq!(changes.first(), Some(&Some(serde_json::json!(origin))));
    assert_eq!(changes.last(), Some(&None), "no origin, no key");
}

#[test]
fn origins_are_validated_and_round_trip() {
    assert_eq!(Origin::worker().as_str(), "worker");
    assert_eq!(Origin::planner().as_str(), "planner");
    let run = Origin::new("run:abc-123").unwrap();
    assert_eq!(run.kind(), "run");
    assert_eq!(run.id(), Some("abc-123"));
    assert_eq!(Origin::worker().id(), None);
    for bad in ["", ":x", "has space", "line\nbreak", &"x".repeat(200)] {
        assert!(Origin::new(bad).is_err(), "{bad:?}");
    }
    let json = serde_json::to_value(&run).unwrap();
    assert_eq!(json, "run:abc-123");
    assert_eq!(serde_json::from_value::<Origin>(json).unwrap(), run);
    assert!(serde_json::from_value::<Origin>(serde_json::json!("bad origin")).is_err());
}
