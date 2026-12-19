//! Board moves through the state machine, active work and the paused column.

use super::*;

#[tokio::test]
async fn board_moves_go_through_the_state_machine_and_refuse_with_reasons() {
    let fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;

    // Not in the transition table.
    let t = fx.task("t").await;
    let out = owner_move(&fx, t.id, core(TaskStatus::Completed)).await;
    let r = out.refusal().unwrap();
    assert_eq!(r.kind, MoveRefusalKind::InvalidTransition);
    assert_eq!(
        (r.task, r.from, r.to),
        (t.id, TaskStatus::Backlog, Some(TaskStatus::Completed))
    );
    assert_eq!(r.allowed, TaskStatus::Backlog.allowed_next());
    assert!(
        r.message.contains("cannot move from backlog to completed"),
        "{}",
        r.message
    );
    assert_eq!(fx.status(t.id).await, TaskStatus::Backlog);

    // Incomplete dependencies: the blockers are named, and who could override.
    let dep = fx.task("Design schema").await;
    let blocked = fx.task_depending_on("Build API", &[dep.id]).await;
    let out = owner_move(&fx, blocked.id, core(TaskStatus::Ready)).await;
    let r = out.refusal().unwrap();
    assert_eq!(r.kind, MoveRefusalKind::DependenciesIncomplete);
    assert_eq!(r.blocking_tasks.len(), 1);
    assert_eq!(r.blocking_tasks[0].id, dep.id);
    assert!(
        r.message.contains("\"Design schema\" (backlog)"),
        "{}",
        r.message
    );
    assert!(
        r.required_role
            .as_deref()
            .unwrap()
            .contains("override dependencies")
    );

    // Starting needs an owner.
    let unowned = fx.task("unowned").await;
    fx.go(unowned.id, TaskStatus::Ready).await;
    let out = owner_move(&fx, unowned.id, core(TaskStatus::InProgress)).await;
    assert_eq!(out.refusal().unwrap().kind, MoveRefusalKind::NeedsAssignee);

    // Completion without evidence: the unverified criteria come back.
    let c = fx
        .task_with_criteria("needs proof", &["tests pass", "docs updated"])
        .await;
    fx.start(c.id, who).await;
    fx.svc
        .record_result(
            c.id,
            TaskResult {
                evidence: vec![evidence(Some(0), true)],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let out = fx
        .svc
        .confirm_move(c.id, core(TaskStatus::Completed), Actor::Owner)
        .await
        .unwrap();
    let r = out.refusal().unwrap();
    assert_eq!(r.kind, MoveRefusalKind::UnverifiedCriteria);
    assert_eq!(r.unverified_criteria.len(), 1);
    assert_eq!(r.unverified_criteria[0].criterion, "docs updated");
    assert_eq!(fx.status(c.id).await, TaskStatus::InProgress);
    // A refusal comes before any request to interrupt the worker.
    let out = owner_move(&fx, c.id, core(TaskStatus::Completed)).await;
    assert_eq!(
        out.refusal().unwrap().kind,
        MoveRefusalKind::UnverifiedCriteria
    );

    // A recorded failure or failing tests veto completion.
    let f = fx.task("failing tests").await;
    fx.start(f.id, who).await;
    fx.svc
        .record_result(
            f.id,
            TaskResult {
                test_results: Some(TestResults {
                    passed: 3,
                    failed: 2,
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let out = fx
        .svc
        .confirm_move(f.id, core(TaskStatus::Completed), Actor::Owner)
        .await
        .unwrap();
    let r = out.refusal().unwrap();
    assert_eq!(r.kind, MoveRefusalKind::FailedResult);
    assert!(r.message.contains("2 failing test(s)"), "{}", r.message);

    // Open subtasks.
    let parent = fx.task("parent").await;
    let child = fx
        .svc
        .create_task(NewTask {
            parent: Some(parent.id),
            ..fx.new_task("child")
        })
        .await
        .unwrap();
    fx.start(parent.id, who).await;
    let out = fx
        .svc
        .confirm_move(parent.id, core(TaskStatus::Completed), Actor::Owner)
        .await
        .unwrap();
    let r = out.refusal().unwrap();
    assert_eq!(r.kind, MoveRefusalKind::OpenSubtasks);
    assert_eq!(r.open_subtasks[0].id, child.id);

    // Finished work never moves; unknown columns are refused, not errors.
    let done = fx.task("done").await;
    fx.finish(done.id, who).await;
    let out = owner_move(&fx, done.id, core(TaskStatus::Backlog)).await;
    assert_eq!(out.refusal().unwrap().kind, MoveRefusalKind::Terminal);
    let out = owner_move(&fx, t.id, ColumnKey::Custom(CustomStatusId::new())).await;
    assert_eq!(out.refusal().unwrap().kind, MoveRefusalKind::UnknownColumn);
    // Custom columns of another company are unknown here as well.
    let elsewhere = fx.add_company("Other").await;
    let foreign = fx
        .svc
        .create_custom_status(NewCustomStatus {
            company: elsewhere,
            name: "Triage".into(),
            colour: String::new(),
            maps_to: TaskStatus::Planned,
            order: None,
        })
        .await
        .unwrap();
    let out = owner_move(&fx, t.id, ColumnKey::Custom(foreign.id)).await;
    assert_eq!(out.refusal().unwrap().kind, MoveRefusalKind::UnknownColumn);
    // A missing task is a real error.
    assert!(matches!(
        fx.svc
            .move_task(TaskId::new(), core(TaskStatus::Ready), Actor::Owner)
            .await
            .unwrap_err(),
        TaskError::NotFound { .. }
    ));
}

#[tokio::test]
async fn a_move_never_silently_interrupts_active_work() {
    let mut fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let t = fx.task("t").await;
    fx.start(t.id, who).await;
    fx.drain();

    // Out of active work: not applied, the application is told to interrupt first.
    for target in [
        TaskStatus::Blocked,
        TaskStatus::Waiting,
        TaskStatus::Paused,
        TaskStatus::Cancelled,
        TaskStatus::Ready,
        TaskStatus::Completed,
    ] {
        let out = owner_move(&fx, t.id, core(target)).await;
        assert_eq!(
            out,
            MoveOutcome::RequiresInterrupt {
                task: t.id,
                assignee: Some(who),
                from: TaskStatus::InProgress,
                requested: core(target),
            },
            "{target}"
        );
    }
    assert_eq!(fx.status(t.id).await, TaskStatus::InProgress);
    assert!(fx.drain().is_empty(), "nothing was written or published");
    assert_eq!(fx.svc.status_history(t.id).await.unwrap().len(), 4);

    // Staying within active work needs no interrupt.
    assert!(
        owner_move(&fx, t.id, core(TaskStatus::Reviewing))
            .await
            .is_moved()
    );
    let developing = ColumnKey::Phase("Developing".into());
    let out = owner_move(&fx, t.id, developing.clone()).await;
    let MoveOutcome::Moved { task, .. } = out else {
        panic!("expected a move, got {out:?}");
    };
    assert_eq!(
        (task.status, task.phase.as_deref()),
        (TaskStatus::InProgress, Some("developing"))
    );
    assert_eq!(fx.svc.get_task(t.id).await.unwrap(), task);
    // Dropping it where it already is does nothing.
    assert!(matches!(
        owner_move(&fx, t.id, developing).await,
        MoveOutcome::Unchanged { .. }
    ));
    fx.drain();
    // Another phase of the same status: presentation only, announced as an update.
    let out = owner_move(&fx, t.id, ColumnKey::Phase("researching".into())).await;
    assert!(out.is_moved());
    let events = fx.drain();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, EventKind::TaskUpdated);
    assert_eq!(events[0].payload["change"], "board_column");
    assert_eq!(events[0].payload["phase"], "researching");

    // Once the run is paused, the confirmed move applies.
    let out = fx
        .svc
        .confirm_move(t.id, core(TaskStatus::Blocked), Actor::Owner)
        .await
        .unwrap();
    let MoveOutcome::Moved { task, .. } = out else {
        panic!("expected a move, got {out:?}");
    };
    assert_eq!((task.status, task.phase), (TaskStatus::Blocked, None));
    assert_eq!(
        task.status_reason.unwrap().message,
        "Moved to blocked on the board by the owner"
    );
    let last = fx.svc.status_history(t.id).await.unwrap().pop().unwrap();
    assert_eq!(
        (last.cause.as_str(), last.actor),
        ("board_move", Actor::Owner)
    );
    // A hand-placed block is a manual hold: the engine does not lift it.
    assert!(
        fx.svc
            .refresh_readiness(fx.company)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(fx.status(t.id).await, TaskStatus::Blocked);

    // Work nobody owns has no run to interrupt: the move applies directly.
    let orphan = fx.task("orphan").await;
    fx.start(orphan.id, who).await;
    fx.go(orphan.id, TaskStatus::Reviewing).await;
    fx.svc.unassign(orphan.id).await.unwrap();
    assert!(
        owner_move(&fx, orphan.id, core(TaskStatus::Waiting))
            .await
            .is_moved()
    );

    // Releasing through the board (confirmed) clears the assignee, as a transition does.
    let rel = fx.task("release me").await;
    fx.start(rel.id, who).await;
    let out = fx
        .svc
        .confirm_move(rel.id, core(TaskStatus::Ready), Actor::Owner)
        .await
        .unwrap();
    let MoveOutcome::Moved { task, .. } = out else {
        panic!("expected a move, got {out:?}");
    };
    assert_eq!((task.status, task.assignee), (TaskStatus::Ready, None));
}

#[tokio::test]
async fn the_paused_column_pauses_and_only_its_origin_column_resumes() {
    let fx = Fx::new().await;
    let t = fx.task("t").await;
    fx.go(t.id, TaskStatus::Planned).await;
    let out = owner_move(&fx, t.id, core(TaskStatus::Paused)).await;
    let MoveOutcome::Moved { task, .. } = out else {
        panic!("expected a move, got {out:?}");
    };
    assert_eq!(task.status, TaskStatus::Paused);
    let info = task.pause.unwrap();
    assert_eq!(
        (info.from, info.scope, info.by),
        (TaskStatus::Planned, PauseScope::Task(t.id), Actor::Owner)
    );

    let out = owner_move(&fx, t.id, core(TaskStatus::Ready)).await;
    let r = out.refusal().unwrap();
    assert_eq!(r.kind, MoveRefusalKind::Paused);
    assert!(r.message.contains("(planned)"), "{}", r.message);
    assert_eq!(fx.status(t.id).await, TaskStatus::Paused);

    let out = owner_move(&fx, t.id, core(TaskStatus::Planned)).await;
    let MoveOutcome::Moved { task, .. } = out else {
        panic!("expected a move, got {out:?}");
    };
    assert_eq!((task.status, task.pause), (TaskStatus::Planned, None));

    // Cancelling straight from the paused column works.
    owner_move(&fx, t.id, core(TaskStatus::Paused)).await;
    assert!(
        owner_move(&fx, t.id, core(TaskStatus::Cancelled))
            .await
            .is_moved()
    );
    assert_eq!(fx.status(t.id).await, TaskStatus::Cancelled);
}
