//! Time accounting and derived progress.

use super::*;

#[tokio::test]
async fn time_is_accounted_from_status_intervals_across_pause_and_resume() {
    let fx = Fx::with_manual_clock().await;
    let who = fx.add_employee("Ada").await;
    let t = fx.task("t").await;
    let created = fx.time();

    fx.advance(Duration::hours(2)); // 2h in backlog: not work
    let started = fx.start(t.id, who).await;
    let first_start = fx.time();
    assert_eq!(started.started_at, Some(first_start));

    fx.advance(Duration::minutes(30)); // 30m of work
    let running = fx.svc.actual_time(t.id).await.unwrap();
    assert!(running.running);
    assert_eq!(running.seconds, 1800.0);

    let paused = fx
        .svc
        .pause_tasks(PauseScope::Task(t.id), Actor::Owner, "lunch")
        .await
        .unwrap();
    assert_eq!(paused.active().len(), 1);
    fx.advance(Duration::hours(5)); // paused: the clock does not run
    let held = fx.svc.actual_time(t.id).await.unwrap();
    assert_eq!((held.seconds, held.running), (1800.0, false));

    fx.svc
        .resume_tasks(PauseScope::Task(t.id), Actor::Owner)
        .await
        .unwrap();
    fx.advance(Duration::minutes(15)); // 15m more work
    fx.go(t.id, TaskStatus::Testing).await;
    fx.advance(Duration::minutes(15)); // testing is work too
    fx.go(t.id, TaskStatus::Waiting).await;
    fx.advance(Duration::hours(1)); // waiting is not
    fx.go(t.id, TaskStatus::InProgress).await;
    fx.advance(Duration::minutes(60));
    let done = fx.svc.complete(t.id, passing(0)).await.unwrap().task;

    // 30 + 15 + 15 + 60 minutes of work.
    assert_eq!(done.active_micros, 120 * 60 * 1_000_000);
    assert_eq!(
        done.started_at,
        Some(first_start),
        "started_at is the FIRST start"
    );
    assert_eq!(done.completed_at, Some(fx.time()));
    fx.advance(Duration::days(3)); // nothing accrues after completion
    let actual = fx.svc.actual_time(t.id).await.unwrap();
    assert_eq!((actual.seconds, actual.running), (7200.0, false));
    assert_eq!(actual.started_at, Some(first_start));

    // The per-status breakdown, computed independently from the history
    // rows, agrees with the accumulator.
    let by_status = fx.svc.time_in_status(t.id).await.unwrap();
    assert!(by_status.complete);
    assert_eq!(by_status.active_seconds, 7200.0);
    assert_eq!(
        by_status.seconds_by_status[&TaskStatus::InProgress],
        105.0 * 60.0
    );
    assert_eq!(
        by_status.seconds_by_status[&TaskStatus::Testing],
        15.0 * 60.0
    );
    assert_eq!(
        by_status.seconds_by_status[&TaskStatus::Paused],
        5.0 * 3600.0
    );
    assert_eq!(by_status.seconds_by_status[&TaskStatus::Waiting], 3600.0);
    assert_eq!(by_status.current, Some(TaskStatus::Completed));
    let total: f64 = by_status.seconds_by_status.values().sum();
    assert_eq!(
        total,
        (done.completed_at.unwrap() - created).num_seconds() as f64
    );
}

#[tokio::test]
async fn time_before_tracking_existed_is_not_invented() {
    let fx = Fx::with_manual_clock().await;
    let who = fx.add_employee("Ada").await;
    let t = fx.task("legacy").await;
    fx.start(t.id, who).await;
    // Simulate a row that was already in progress when the columns were added.
    sqlx::query("UPDATE tasks SET status_changed_at = NULL, started_at = NULL WHERE id = ?")
        .bind(t.id.to_string())
        .execute(fx.db.pool())
        .await
        .unwrap();
    fx.advance(Duration::hours(4));
    let unknown = fx.svc.actual_time(t.id).await.unwrap();
    assert_eq!(
        (unknown.seconds, unknown.running, unknown.started_at),
        (0.0, false, None)
    );
    let moved = fx.go(t.id, TaskStatus::Reviewing).await;
    assert_eq!(
        moved.active_micros, 0,
        "an interval of unknown length adds nothing"
    );
    assert_eq!(moved.started_at, Some(fx.time()));
    fx.advance(Duration::minutes(10));
    assert_eq!(fx.svc.actual_time(t.id).await.unwrap().seconds, 600.0);
}

#[tokio::test]
async fn task_progress_is_derived_and_the_note_is_only_a_note() {
    let mut fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;

    // No subtasks, no criteria: nothing measurable until it is done.
    let plain = fx.task("plain").await;
    fx.start(plain.id, who).await;
    let p = fx.svc.task_progress(plain.id).await.unwrap();
    assert_eq!((p.percent, p.basis), (Some(0.0), TaskProgressBasis::Status));
    fx.drain();

    // An agent may say what it likes; the number does not move.
    let noted = fx
        .svc
        .acting_as(Actor::Employee(who))
        .set_progress_note(plain.id, Some("  90% done, trust me ".into()))
        .await
        .unwrap();
    let note = noted.progress_note.clone().unwrap();
    assert_eq!(note.text, "90% done, trust me");
    assert!(note.self_reported);
    assert_eq!(note.by, Actor::Employee(who));
    assert_eq!(fx.svc.get_task(plain.id).await.unwrap(), noted);
    let events = fx.drain_kind(EventKind::TaskUpdated);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].payload["change"], "progress_note");
    assert_eq!(events[0].payload["self_reported"], true);
    let p = fx.svc.task_progress(plain.id).await.unwrap();
    assert_eq!(p.percent, Some(0.0));
    assert_eq!(p.self_reported_note.unwrap().text, "90% done, trust me");
    let cleared = fx.svc.set_progress_note(plain.id, None).await.unwrap();
    assert_eq!(cleared.progress_note, None);
    fx.svc.complete(plain.id, passing(0)).await.unwrap();
    assert_eq!(
        fx.svc.task_progress(plain.id).await.unwrap().percent,
        Some(100.0)
    );

    // Criteria: verified share, never 100 before completion.
    let c = fx
        .task_with_criteria("criteria", &["a", "b", "c", "d"])
        .await;
    fx.start(c.id, who).await;
    fx.svc
        .record_result(
            c.id,
            TaskResult {
                evidence: vec![evidence(Some(0), true), evidence(Some(1), false)],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let p = fx.svc.task_progress(c.id).await.unwrap();
    assert_eq!(
        (p.percent, p.basis, p.done, p.total),
        (Some(25.0), TaskProgressBasis::Criteria, 1, 4)
    );
    fx.svc.record_result(c.id, passing(4)).await.unwrap();
    assert_eq!(
        fx.svc.task_progress(c.id).await.unwrap().percent,
        Some(99.0)
    );

    // Subtasks: mean of the live children, cancelled ones ignored.
    let parent = fx.task("parent").await;
    let mut kids = Vec::new();
    for title in ["k1", "k2", "k3"] {
        let k = fx
            .svc
            .create_task(NewTask {
                parent: Some(parent.id),
                ..fx.new_task(title)
            })
            .await
            .unwrap();
        kids.push(k.id);
    }
    fx.finish(kids[0], who).await;
    fx.svc.cancel(kids[2], "dropped").await.unwrap();
    let p = fx.svc.task_progress(parent.id).await.unwrap();
    assert_eq!(
        (p.percent, p.basis, p.done, p.total),
        (Some(50.0), TaskProgressBasis::Subtasks, 1, 2)
    );
    assert_eq!(fx.svc.task_progress(kids[2]).await.unwrap().percent, None);
    assert_eq!(fx.svc.task_detail(parent.id).await.unwrap().progress, p);
}
