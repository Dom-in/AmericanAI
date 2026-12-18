//! Board moves and ordering, custom columns, claims, links, completion
//! reports and dependency overrides.

mod common;

use aai_core::id::{EmployeeId, TaskId};
use aai_core::{CoreError, EventBus, EventKind};
use aai_storage::Db;
use aai_tasks::repo::TaskRepo;
use aai_tasks::{
    Actor, AuthorityView, ColumnKey, CompletionReport, CustomStatusId, CustomStatusPatch, LinkKind,
    MoveOutcome, MoveRefusalKind, NewCustomStatus, NewLink, NewTask, PauseScope, Placement,
    SortKey, TaskError, TaskFilter, TaskResult, TaskService, TaskSort, TaskStatus, TestResults,
};
use common::{Fx, evidence, passing};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

fn core(status: TaskStatus) -> ColumnKey {
    ColumnKey::Core(status)
}

async fn owner_move(fx: &Fx, task: TaskId, to: ColumnKey) -> MoveOutcome {
    fx.svc.move_task(task, to, Actor::Owner).await.unwrap()
}

// ------------------------------------------------------------ board moves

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

#[tokio::test]
async fn custom_columns_map_onto_core_statuses() {
    let fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let columns = fx.svc.board_columns(fx.company).await.unwrap();
    assert_eq!(columns.len(), 15);
    assert!(columns.iter().all(|c| c.builtin));
    assert!(columns.windows(2).all(|w| w[0].order < w[1].order));

    let design = fx
        .svc
        .create_custom_status(NewCustomStatus {
            company: fx.company,
            name: " Design review ".into(),
            colour: "#7c3aed".into(),
            maps_to: TaskStatus::Reviewing,
            order: None,
        })
        .await
        .unwrap();
    assert_eq!((design.name.as_str(), design.order), ("Design review", 950));
    // Names are unique per company and must not shadow built-in columns.
    for (name, expect) in [
        ("design REVIEW", "already has a column"),
        ("In Progress", "built-in column"),
    ] {
        let err = fx
            .svc
            .create_custom_status(NewCustomStatus {
                company: fx.company,
                name: name.into(),
                colour: String::new(),
                maps_to: TaskStatus::Planned,
                order: None,
            })
            .await
            .unwrap_err();
        assert!(
            matches!(&err, TaskError::Conflict(m) if m.contains(expect)),
            "{err}"
        );
    }
    let columns = fx.svc.board_columns(fx.company).await.unwrap();
    let i = columns
        .iter()
        .position(|c| c.key == ColumnKey::Custom(design.id))
        .unwrap();
    assert_eq!(
        (columns[i - 1].name.as_str(), columns[i + 1].name.as_str()),
        ("Reviewing", "Blocked")
    );
    assert_eq!(columns[i].maps_to, TaskStatus::Reviewing);
    assert_eq!(columns[i].colour.as_deref(), Some("#7c3aed"));

    // Moving into the custom column is a real transition to the status it maps to.
    let t = fx.task("t").await;
    let out = owner_move(&fx, t.id, ColumnKey::Custom(design.id)).await;
    assert_eq!(
        out.refusal().unwrap().kind,
        MoveRefusalKind::InvalidTransition,
        "backlog cannot jump to reviewing, custom column or not"
    );
    fx.start(t.id, who).await;
    let out = owner_move(&fx, t.id, ColumnKey::Custom(design.id)).await;
    let MoveOutcome::Moved { task, .. } = out else {
        panic!("expected a move, got {out:?}");
    };
    assert_eq!(
        (task.status, task.custom_status),
        (TaskStatus::Reviewing, Some(design.id))
    );
    let board = fx.svc.board(fx.company, None).await.unwrap();
    assert_eq!(board.lanes.len(), 16);
    let lane = |key: &ColumnKey| {
        board
            .lanes
            .iter()
            .find(|l| &l.column.key == key)
            .unwrap()
            .tasks
            .iter()
            .map(|t| t.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(lane(&ColumnKey::Custom(design.id)), vec![t.id]);
    assert!(lane(&core(TaskStatus::Reviewing)).is_empty());
    assert_eq!(
        fx.svc.task_detail(t.id).await.unwrap().column,
        ColumnKey::Custom(design.id)
    );

    // Back to the plain column of the same status: presentation only.
    let out = owner_move(&fx, t.id, core(TaskStatus::Reviewing)).await;
    let MoveOutcome::Moved { task, .. } = out else {
        panic!("expected a move, got {out:?}");
    };
    assert_eq!(
        (task.status, task.custom_status),
        (TaskStatus::Reviewing, None)
    );
    // A status change drops the custom column that belonged to the old status.
    owner_move(&fx, t.id, ColumnKey::Custom(design.id)).await;
    let moved = fx.go(t.id, TaskStatus::Testing).await;
    assert_eq!(moved.custom_status, None);

    // Remapping or deleting a column detaches its tasks; they keep their status.
    fx.go(t.id, TaskStatus::Reviewing).await;
    owner_move(&fx, t.id, ColumnKey::Custom(design.id)).await;
    let remapped = fx
        .svc
        .update_custom_status(
            design.id,
            CustomStatusPatch {
                maps_to: Some(TaskStatus::Testing),
                colour: Some("teal".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        (remapped.maps_to, remapped.colour.as_str()),
        (TaskStatus::Testing, "teal")
    );
    let after = fx.svc.get_task(t.id).await.unwrap();
    assert_eq!(
        (after.status, after.custom_status),
        (TaskStatus::Reviewing, None)
    );
    owner_move(&fx, t.id, ColumnKey::Custom(design.id)).await;
    assert_eq!(fx.status(t.id).await, TaskStatus::Testing);
    fx.svc.delete_custom_status(design.id).await.unwrap();
    let after = fx.svc.get_task(t.id).await.unwrap();
    assert_eq!(
        (after.status, after.custom_status),
        (TaskStatus::Testing, None)
    );
    assert!(
        fx.svc
            .list_custom_statuses(fx.company)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(matches!(
        fx.svc.delete_custom_status(design.id).await.unwrap_err(),
        TaskError::NotFound { .. }
    ));
}

#[tokio::test]
async fn phases_belong_to_work_in_progress() {
    let fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let t = fx.task("t").await;
    let err = fx
        .svc
        .set_phase(t.id, Some("researching".into()))
        .await
        .unwrap_err();
    assert!(matches!(err, TaskError::Conflict(_)));
    fx.start(t.id, who).await;
    let custom = fx
        .svc
        .set_phase(t.id, Some("  Pair programming ".into()))
        .await
        .unwrap();
    assert_eq!(custom.phase.as_deref(), Some("Pair programming"));
    // A user-defined phase has no column of its own: it stays under In Progress.
    assert_eq!(
        fx.svc.task_detail(t.id).await.unwrap().column,
        core(TaskStatus::InProgress)
    );
    let builtin = fx
        .svc
        .set_phase(t.id, Some("DEVELOPING".into()))
        .await
        .unwrap();
    assert_eq!(builtin.phase.as_deref(), Some("developing"));
    assert_eq!(
        fx.svc.task_detail(t.id).await.unwrap().column,
        ColumnKey::Phase("developing".into())
    );
    // Leaving InProgress clears the phase; the state machine never looked at it.
    let reviewing = fx.go(t.id, TaskStatus::Reviewing).await;
    assert_eq!(reviewing.phase, None);
    assert_eq!(fx.svc.get_task(t.id).await.unwrap().phase, None);
}

#[tokio::test]
async fn reordering_keeps_one_manual_order_per_company() {
    let fx = Fx::new().await;
    let a = fx.task("a").await;
    let b = fx.task("b").await;
    let c = fx.task("c").await;
    let order = || async {
        fx.svc
            .list_tasks_sorted(
                &TaskFilter::company(fx.company),
                TaskSort::by(SortKey::Rank),
            )
            .await
            .unwrap()
            .into_iter()
            .map(|t| t.title)
            .collect::<Vec<_>>()
            .join("")
    };
    assert_eq!(order().await, "abc", "new tasks go to the bottom");
    assert!(a.rank < b.rank && b.rank < c.rank);

    fx.svc.reorder(c.id, Placement::Before(a.id)).await.unwrap();
    assert_eq!(order().await, "cab");
    fx.svc.reorder(a.id, Placement::After(b.id)).await.unwrap();
    assert_eq!(order().await, "cba");
    fx.svc.reorder(a.id, Placement::Top).await.unwrap();
    assert_eq!(order().await, "acb");
    fx.svc.reorder(a.id, Placement::Bottom).await.unwrap();
    assert_eq!(order().await, "cba");

    // Squeeze tasks between the same two neighbours until the gap is used
    // up: ranks get respaced, the order never changes.
    for i in 0..30 {
        let (mover, anchor) = if i % 2 == 0 {
            (a.id, b.id)
        } else {
            (c.id, b.id)
        };
        fx.svc
            .reorder(mover, Placement::After(anchor))
            .await
            .unwrap();
        let expected = match i {
            0 => "cba",
            _ if i % 2 == 0 => "bac",
            _ => "bca",
        };
        assert_eq!(order().await, expected, "iteration {i}");
    }
    let ranks: Vec<i64> = fx
        .svc
        .list_tasks(&TaskFilter::company(fx.company))
        .await
        .unwrap()
        .iter()
        .map(|t| t.rank)
        .collect();
    let mut unique = ranks.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), ranks.len(), "ranks stay distinct");

    // Legacy rows that all share rank 0 are respaced before the first reorder.
    sqlx::query("UPDATE tasks SET rank = 0")
        .execute(fx.db.pool())
        .await
        .unwrap();
    fx.svc.reorder(c.id, Placement::Before(b.id)).await.unwrap();
    assert_eq!(order().await, "acb");

    let err = fx
        .svc
        .reorder(a.id, Placement::Before(a.id))
        .await
        .unwrap_err();
    assert!(matches!(err, TaskError::Invalid(_)));
    let other_company = fx.add_company("Other").await;
    let foreign = fx
        .svc
        .create_task(NewTask::new(other_company, "foreign"))
        .await
        .unwrap();
    assert!(matches!(
        fx.svc
            .reorder(a.id, Placement::After(foreign.id))
            .await
            .unwrap_err(),
        TaskError::CrossCompany(_)
    ));
}

// ----------------------------------------------------------------- claims

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_claims_have_exactly_one_winner() {
    let mut fx = Fx::new().await;
    let t = fx.task("contested").await;
    fx.go(t.id, TaskStatus::Ready).await;
    let mut employees = Vec::new();
    for i in 0..12 {
        employees.push(fx.add_employee(&format!("agent {i}")).await);
    }
    fx.drain();

    let mut handles = Vec::new();
    for e in &employees {
        let svc = fx.svc.clone();
        let (task, employee) = (t.id, *e);
        handles.push(tokio::spawn(async move {
            (employee, svc.claim(task, employee).await)
        }));
    }
    let mut winners = Vec::new();
    let mut losers = 0;
    for h in handles {
        match h.await.unwrap() {
            (e, Ok(claim)) => {
                assert_eq!(claim.from, TaskStatus::Ready);
                assert_eq!(claim.task.status, TaskStatus::InProgress);
                winners.push(e);
            }
            (
                e,
                Err(TaskError::ClaimRejected {
                    employee,
                    holder,
                    status,
                    ..
                }),
            ) => {
                assert_eq!(employee, e);
                assert!(holder.is_some());
                assert_eq!(status, TaskStatus::InProgress);
                losers += 1;
            }
            (_, Err(other)) => panic!("unexpected error: {other}"),
        }
    }
    assert_eq!(winners.len(), 1, "exactly one agent may start the task");
    assert_eq!(losers, employees.len() - 1);
    let stored = fx.svc.get_task(t.id).await.unwrap();
    assert_eq!(stored.assignee, Some(winners[0]));
    assert_eq!(stored.status, TaskStatus::InProgress);
    assert!(stored.started_at.is_some());

    // One claim in the history, attributed to the winner; one pair of events.
    let history = fx.svc.status_history(t.id).await.unwrap();
    let claims: Vec<_> = history.iter().filter(|h| h.cause == "claimed").collect();
    assert_eq!(claims.len(), 1);
    assert_eq!(claims[0].actor, Actor::Employee(winners[0]));
    assert_eq!(
        (claims[0].from, claims[0].to),
        (Some(TaskStatus::Ready), TaskStatus::InProgress)
    );
    let events = fx.drain();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].kind, EventKind::TaskAssigned);
    assert_eq!(events[1].kind, EventKind::TaskStatusChanged);
    assert_eq!(events[1].payload["cause"], "claimed");

    // The winner cannot start it a second time either.
    assert!(matches!(
        fx.svc.claim(t.id, winners[0]).await.unwrap_err(),
        TaskError::ClaimRejected { .. }
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_claim_is_atomic_in_the_database_itself() {
    // A file database with a real pool, and the compare-and-set issued
    // directly, without the service's in-process lock in the way.
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("claims.db")).await.unwrap();
    let svc = TaskService::new(db.clone(), EventBus::new(64));
    let company = aai_core::id::CompanyId::new();
    sqlx::query("INSERT INTO companies (id, name, created_at, updated_at) VALUES (?, 'Acme', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')")
        .bind(company.to_string())
        .execute(db.pool())
        .await
        .unwrap();
    let mut employees = Vec::new();
    for i in 0..8 {
        let id = EmployeeId::new();
        sqlx::query(
            "INSERT INTO employees (id, company_id, name, title, role_kind, status, created_at)
             VALUES (?, ?, ?, 'Engineer', 'specialist', 'active', '2026-01-01T00:00:00Z')",
        )
        .bind(id.to_string())
        .bind(company.to_string())
        .bind(format!("agent {i}"))
        .execute(db.pool())
        .await
        .unwrap();
        employees.push(id);
    }
    for round in 0..5 {
        let t = svc
            .create_task(NewTask {
                status: Some(TaskStatus::Ready),
                ..NewTask::new(company, format!("round {round}"))
            })
            .await
            .unwrap();
        let mut handles = Vec::new();
        for e in &employees {
            let repo = TaskRepo::new(db.pool().clone());
            let (task, employee) = (t.id, *e);
            handles.push(tokio::spawn(async move {
                repo.try_claim(
                    task,
                    company,
                    employee,
                    aai_core::now(),
                    Actor::Employee(employee),
                )
                .await
                .unwrap()
            }));
        }
        let mut won = 0;
        for h in handles {
            if h.await.unwrap().is_some() {
                won += 1;
            }
        }
        assert_eq!(won, 1, "round {round}");
        let history = svc.status_history(t.id).await.unwrap();
        assert_eq!(history.iter().filter(|h| h.cause == "claimed").count(), 1);
    }
    db.close().await;
}

#[tokio::test]
async fn claims_respect_ownership_and_dependencies() {
    let fx = Fx::new().await;
    let ada = fx.add_employee("Ada").await;
    let bob = fx.add_employee("Bob").await;

    // Assigned to Ada: Bob cannot take it, Ada can start it.
    let t = fx.task("t").await;
    fx.go(t.id, TaskStatus::Ready).await;
    fx.svc.assign(t.id, ada).await.unwrap();
    let err = fx.svc.claim(t.id, bob).await.unwrap_err();
    let TaskError::ClaimRejected { holder, reason, .. } = &err else {
        panic!("{err}");
    };
    assert_eq!(*holder, Some(ada));
    assert!(reason.contains("assigned to employee"), "{reason}");
    assert_eq!(CoreError::from(err).code(), "conflict");
    let claim = fx.svc.claim(t.id, ada).await.unwrap();
    assert_eq!(
        (claim.from, claim.task.status),
        (TaskStatus::Assigned, TaskStatus::InProgress)
    );
    assert_eq!(claim.task.started_at, Some(claim.claimed_at));

    // Not startable: backlog, or Ready by stale state with an open dependency.
    let backlog = fx.task("backlog").await;
    assert!(matches!(
        fx.svc.claim(backlog.id, bob).await.unwrap_err(),
        TaskError::ClaimRejected { .. }
    ));
    let dep = fx.task("dep").await;
    let gated = fx.task_depending_on("gated", &[dep.id]).await;
    fx.force_status(gated.id, TaskStatus::Ready).await;
    let err = fx.svc.claim(gated.id, bob).await.unwrap_err();
    assert!(
        matches!(&err, TaskError::ClaimRejected { reason, .. } if reason.contains("incomplete dependencies")),
        "{err}"
    );
    assert_eq!(fx.svc.get_task(gated.id).await.unwrap().assignee, None);

    // Unknown or foreign employees are rejected before anything is tried.
    assert!(matches!(
        fx.svc
            .claim(backlog.id, EmployeeId::new())
            .await
            .unwrap_err(),
        TaskError::NotFound { .. }
    ));
    let other = fx.add_company("Other").await;
    let outsider = fx.add_employee_in(other, "Eve").await;
    assert!(matches!(
        fx.svc.claim(backlog.id, outsider).await.unwrap_err(),
        TaskError::CrossCompany(_)
    ));
}

// ----------------------------------------------- links, completion report

#[tokio::test]
async fn links_and_completion_reports_are_stored_with_the_task() {
    let mut fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let t = fx.task_with_criteria("t", &["works"]).await;
    fx.start(t.id, who).await;
    fx.drain();
    let worker = fx.svc.acting_as(Actor::Employee(who));

    let pr = worker
        .add_link(
            t.id,
            NewLink::new(LinkKind::PullRequest, " https://example.test/pr/12 ").titled("Fix login"),
        )
        .await
        .unwrap();
    assert_eq!(pr.reference, "https://example.test/pr/12");
    assert_eq!(pr.added_by, Actor::Employee(who));
    let commit = worker
        .add_link(t.id, NewLink::new(LinkKind::Commit, "9f2c1ab"))
        .await
        .unwrap();
    worker
        .add_link(t.id, NewLink::new(LinkKind::File, "src/auth/login.rs"))
        .await
        .unwrap();
    worker
        .add_link(t.id, NewLink::new(LinkKind::Run, "run-42"))
        .await
        .unwrap();
    // The same reference twice is one link.
    let again = fx
        .svc
        .add_link(t.id, NewLink::new(LinkKind::Commit, "9f2c1ab"))
        .await
        .unwrap();
    assert_eq!(again, commit);
    let links = fx.svc.list_links(t.id).await.unwrap();
    let kinds: Vec<LinkKind> = links.iter().map(|l| l.kind).collect();
    assert_eq!(
        kinds,
        vec![
            LinkKind::PullRequest,
            LinkKind::Commit,
            LinkKind::File,
            LinkKind::Run
        ]
    );
    assert_eq!(fx.svc.task_detail(t.id).await.unwrap().links, links);
    let events = fx.drain_kind(EventKind::TaskUpdated);
    assert_eq!(events.len(), 4);
    assert_eq!(events[0].payload["change"], "link_added");
    assert_eq!(events[0].payload["kind"], "pull_request");

    fx.svc.remove_link(commit.id).await.unwrap();
    assert_eq!(fx.svc.list_links(t.id).await.unwrap().len(), 3);
    assert!(matches!(
        fx.svc.remove_link(commit.id).await.unwrap_err(),
        TaskError::NotFound { .. }
    ));
    assert!(matches!(
        fx.svc
            .add_link(t.id, NewLink::new(LinkKind::Url, "   "))
            .await
            .unwrap_err(),
        TaskError::Invalid(_)
    ));

    // The report is stored with the result; it is not evidence.
    let report = CompletionReport {
        summary: " Login no longer loops ".into(),
        what_changed: vec!["session cookie is set before redirect".into(), "  ".into()],
        how_verified: vec!["integration test login_roundtrip".into()],
        follow_ups: vec!["rate-limit the endpoint".into()],
    };
    let stored = worker.record_completion_report(t.id, report).await.unwrap();
    let saved = stored.result.clone().unwrap().completion_report.unwrap();
    assert_eq!(saved.summary, "Login no longer loops");
    assert_eq!(saved.what_changed.len(), 1);
    assert_eq!(fx.svc.get_task(t.id).await.unwrap(), stored);
    let err = fx
        .svc
        .transition(t.id, aai_tasks::Transition::to(TaskStatus::Completed))
        .await
        .unwrap_err();
    assert!(
        matches!(err, TaskError::UnverifiedCriteria { .. }),
        "a report alone completes nothing"
    );
    // Supplying it with the evidence at completion keeps both.
    let mut result = passing(1);
    result.completion_report = Some(saved.clone());
    let done = fx.svc.complete(t.id, result).await.unwrap().task;
    assert_eq!(done.result.unwrap().completion_report, Some(saved));
    assert!(matches!(
        fx.svc
            .record_completion_report(t.id, CompletionReport::default())
            .await
            .unwrap_err(),
        TaskError::Conflict(_)
    ));
}

// -------------------------------------------------------------- overrides

/// An org chart in which only the listed employees may override dependencies.
struct Org {
    managers: Vec<EmployeeId>,
    asked: AtomicUsize,
}

#[async_trait::async_trait]
impl AuthorityView for Org {
    async fn may_override_dependencies(
        &self,
        actor: Actor,
        _task: TaskId,
    ) -> Result<bool, CoreError> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        Ok(actor.employee().is_some_and(|e| self.managers.contains(&e)))
    }
}

#[tokio::test]
async fn overriding_a_dependency_requires_authority_and_is_audited() {
    let mut fx = Fx::new().await;
    let manager = fx.add_employee("Grace").await;
    let worker = fx.add_employee("Ada").await;
    let dep = fx.task("Design schema").await;
    let t = fx
        .svc
        .create_task(NewTask {
            dependencies: vec![dep.id],
            spec: aai_tasks::TaskSpec {
                acceptance_criteria: vec!["api responds".into()],
                ..Default::default()
            },
            ..fx.new_task("Build API")
        })
        .await
        .unwrap();
    let blockers = TaskFilter::company(fx.company).with_blockers(true);
    assert_eq!(fx.svc.list_tasks(&blockers).await.unwrap().len(), 1);

    // Without an authority view, nobody but the owner may.
    for actor in [Actor::Employee(manager), Actor::System] {
        let err = fx
            .svc
            .override_dependency(t.id, dep.id, actor, "we cannot wait")
            .await
            .unwrap_err();
        assert!(matches!(err, TaskError::NotAuthorised(_)), "{err}");
    }
    let org = Arc::new(Org {
        managers: vec![manager],
        asked: AtomicUsize::new(0),
    });
    let svc = fx.svc.with_authority(org.clone());
    // The view decides: an ordinary employee is refused...
    let err = svc
        .override_dependency(t.id, dep.id, Actor::Employee(worker), "I want to start")
        .await
        .unwrap_err();
    assert!(
        matches!(&err, TaskError::NotAuthorised(m) if m.contains("Build API")),
        "{err}"
    );
    assert_eq!(CoreError::from(err).code(), "permission_denied");
    assert_eq!(org.asked.load(Ordering::SeqCst), 1);
    assert_eq!(
        fx.status(t.id).await,
        TaskStatus::Backlog,
        "nothing changed"
    );
    assert!(
        svc.list_dependency_overrides(t.id)
            .await
            .unwrap()
            .is_empty()
    );
    // ...a justification is mandatory...
    let err = svc
        .override_dependency(t.id, dep.id, Actor::Employee(manager), "   ")
        .await
        .unwrap_err();
    assert!(matches!(err, TaskError::Invalid(_)));
    fx.drain();

    // ...and the authorised manager's decision is recorded and published.
    let record = svc
        .override_dependency(
            t.id,
            dep.id,
            Actor::Employee(manager),
            "schema is frozen in practice; API work can begin",
        )
        .await
        .unwrap();
    assert_eq!(record.actor, Actor::Employee(manager));
    let events = fx.drain();
    let audit = events
        .iter()
        .find(|e| e.payload["change"] == "dependency_overridden")
        .unwrap();
    assert_eq!(audit.kind, EventKind::TaskUpdated);
    assert_eq!(
        audit.payload["actor"],
        serde_json::json!({"kind": "employee", "id": manager})
    );
    assert_eq!(audit.payload["depends_on_id"], serde_json::json!(dep.id));
    assert_eq!(
        audit.payload["justification"],
        "schema is frozen in practice; API work can begin"
    );
    assert!(audit.summary.contains("overridden by employee"));

    // The task is startable now; the dependency itself is untouched and still listed.
    assert_eq!(fx.status(t.id).await, TaskStatus::Ready);
    assert_eq!(fx.status(dep.id).await, TaskStatus::Backlog);
    let detail = fx.svc.task_detail(t.id).await.unwrap();
    assert_eq!(detail.dependency_overrides, vec![record.clone()]);
    assert_eq!(detail.dependencies.len(), 1);
    assert!(detail.blocking.is_empty());
    assert!(fx.svc.list_tasks(&blockers).await.unwrap().is_empty());
    let promoted = fx.svc.status_history(t.id).await.unwrap().pop().unwrap();
    assert_eq!(
        (promoted.to, promoted.cause.as_str(), promoted.actor),
        (
            TaskStatus::Ready,
            "dependency_change",
            Actor::Employee(manager)
        )
    );
    // A full recomputation does not undo the decision.
    assert!(
        fx.svc
            .refresh_readiness(fx.company)
            .await
            .unwrap()
            .is_empty()
    );
    let claim = fx.svc.claim(t.id, worker).await.unwrap();
    assert_eq!(claim.task.status, TaskStatus::InProgress);

    // Nothing else is weakened: completion still needs its evidence.
    let err = fx
        .svc
        .complete(t.id, TaskResult::default())
        .await
        .unwrap_err();
    assert!(matches!(err, TaskError::UnverifiedCriteria { .. }));

    // The owner needs no view, and is never asked about.
    let dep2 = fx.task("dep2").await;
    let t2 = fx.task_depending_on("t2", &[dep2.id]).await;
    let asked = org.asked.load(Ordering::SeqCst);
    fx.svc
        .override_dependency(t2.id, dep2.id, Actor::Owner, "owner's call")
        .await
        .unwrap();
    assert_eq!(org.asked.load(Ordering::SeqCst), asked);
    assert_eq!(fx.status(t2.id).await, TaskStatus::Ready);

    // Revoking restores the rule for work that has not started.
    fx.svc
        .revoke_dependency_override(t2.id, dep2.id, Actor::Owner)
        .await
        .unwrap();
    assert_eq!(fx.status(t2.id).await, TaskStatus::Planned);
    assert!(matches!(
        fx.svc
            .revoke_dependency_override(t2.id, dep2.id, Actor::Owner)
            .await
            .unwrap_err(),
        TaskError::NotFound { .. }
    ));
    // Removing the dependency edge removes its override with it.
    fx.svc
        .override_dependency(t2.id, dep2.id, Actor::Owner, "again")
        .await
        .unwrap();
    fx.svc.remove_dependency(t2.id, dep2.id).await.unwrap();
    fx.svc.add_dependency(t2.id, dep2.id).await.unwrap();
    assert!(
        fx.svc
            .list_dependency_overrides(t2.id)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(fx.status(t2.id).await, TaskStatus::Planned);

    // Only a real, incomplete dependency can be overridden.
    let unrelated = fx.task("unrelated").await;
    assert!(matches!(
        fx.svc
            .override_dependency(t2.id, unrelated.id, Actor::Owner, "x")
            .await
            .unwrap_err(),
        TaskError::NotFound { .. }
    ));
    fx.finish(dep2.id, worker).await;
    assert!(matches!(
        fx.svc
            .override_dependency(t2.id, dep2.id, Actor::Owner, "x")
            .await
            .unwrap_err(),
        TaskError::Invalid(_)
    ));
}

#[tokio::test]
async fn a_failing_authority_lookup_is_an_error_not_an_approval() {
    struct Broken;
    #[async_trait::async_trait]
    impl AuthorityView for Broken {
        async fn may_override_dependencies(
            &self,
            _actor: Actor,
            _task: TaskId,
        ) -> Result<bool, CoreError> {
            Err(CoreError::Internal("org chart unavailable".into()))
        }
    }
    let fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let dep = fx.task("dep").await;
    let t = fx.task_depending_on("t", &[dep.id]).await;
    let err = fx
        .svc
        .with_authority(Arc::new(Broken))
        .override_dependency(t.id, dep.id, Actor::Employee(who), "please")
        .await
        .unwrap_err();
    assert!(
        matches!(&err, TaskError::Authority(m) if m.contains("org chart unavailable")),
        "{err}"
    );
    assert_eq!(fx.status(t.id).await, TaskStatus::Backlog);
}

// ------------------------------------------- who may change a task's record

fn not_authorised<T: std::fmt::Debug>(r: Result<T, TaskError>) -> bool {
    matches!(r, Err(TaskError::NotAuthorised(_)))
}

#[tokio::test]
async fn only_the_assignee_manager_owner_or_system_may_change_a_task() {
    let fx = Fx::new().await;
    let worker = fx.add_employee("Ada").await;
    let outsider = fx.add_employee("Eve").await;
    let manager = fx.add_employee("Max").await;
    let t = fx.task_with_criteria("t", &["works"]).await;
    fx.start(t.id, worker).await;
    fx.svc
        .update_task(
            t.id,
            aai_tasks::TaskPatch {
                responsible_manager: Some(Some(manager)),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let eve = fx.svc.acting_as(Actor::Employee(outsider));

    assert!(not_authorised(
        eve.add_link(t.id, NewLink::new(LinkKind::Commit, "abc"))
            .await
    ));
    assert!(not_authorised(
        eve.set_progress_note(t.id, Some("all done".into())).await
    ));
    assert!(not_authorised(
        eve.record_result(
            t.id,
            TaskResult {
                summary: "hijacked".into(),
                ..Default::default()
            }
        )
        .await
    ));
    assert!(not_authorised(
        eve.record_completion_report(
            t.id,
            CompletionReport {
                summary: "mine".into(),
                ..Default::default()
            }
        )
        .await
    ));
    let link = fx
        .svc
        .acting_as(Actor::Employee(worker))
        .add_link(t.id, NewLink::new(LinkKind::Commit, "abc"))
        .await
        .unwrap();
    assert!(not_authorised(eve.remove_link(link.id).await));
    // Nothing the outsider tried was stored.
    let stored = fx.svc.get_task(t.id).await.unwrap();
    assert!(stored.result.is_none() && stored.progress_note.is_none());
    assert_eq!(fx.svc.list_links(t.id).await.unwrap().len(), 1);

    // The responsible manager, the owner and the system may.
    fx.svc
        .acting_as(Actor::Employee(manager))
        .set_progress_note(t.id, Some("on track".into()))
        .await
        .unwrap();
    fx.svc
        .acting_as(Actor::Owner)
        .add_link(t.id, NewLink::new(LinkKind::Url, "https://example.test"))
        .await
        .unwrap();
    fx.svc.remove_link(link.id).await.unwrap();
}

#[tokio::test]
async fn a_worker_cannot_verify_their_own_task_and_review_evidence_is_kept() {
    let fx = Fx::new().await;
    let worker = fx.add_employee("Ada").await;
    let manager = fx.add_employee("Max").await;
    let t = fx.task_with_criteria("t", &["tests pass", "docs"]).await;
    fx.start(t.id, worker).await;
    fx.svc
        .update_task(
            t.id,
            aai_tasks::TaskPatch {
                responsible_manager: Some(Some(manager)),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let ada = fx.svc.acting_as(Actor::Employee(worker));
    let max = fx.svc.acting_as(Actor::Employee(manager));

    // The worker cannot add evidence, by recording or by completing.
    assert!(not_authorised(ada.record_result(t.id, passing(2)).await));
    assert!(not_authorised(ada.complete(t.id, passing(2)).await));
    assert!(not_authorised(
        ada.record_result(
            t.id,
            TaskResult {
                test_results: Some(TestResults {
                    passed: 10,
                    ..Default::default()
                }),
                ..Default::default()
            }
        )
        .await
    ));
    assert!(fx.svc.get_task(t.id).await.unwrap().result.is_none());

    // The reviewer's evidence is stamped with their id.
    let reviewed = max
        .record_result(
            t.id,
            TaskResult {
                evidence: vec![evidence(Some(0), true)],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let review = reviewed.result.unwrap().evidence;
    assert_eq!(review.len(), 1);
    assert_eq!(review[0].verified_by, Some(manager));

    // A later hand-in by the worker (or anyone) without that evidence keeps it.
    let handed_in = ada
        .record_result(
            t.id,
            TaskResult {
                summary: "implemented".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let result = handed_in.result.unwrap();
    assert_eq!(result.summary, "implemented");
    assert_eq!(result.evidence, review);
    let by_system = fx
        .svc
        .record_result(
            t.id,
            TaskResult {
                summary: "runtime summary".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(by_system.result.unwrap().evidence, review);
    // Resending what is stored is fine for the worker.
    ada.record_result(
        t.id,
        TaskResult {
            evidence: review.clone(),
            ..Default::default()
        },
    )
    .await
    .unwrap();

    // The owner completes it with the remaining criterion; the reviewer's verdict stays.
    let done = fx
        .svc
        .acting_as(Actor::Owner)
        .record_result(
            t.id,
            TaskResult {
                evidence: vec![evidence(Some(1), true)],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(done.result.as_ref().unwrap().evidence.len(), 2);
    assert!(
        fx.svc
            .transition(t.id, aai_tasks::Transition::to(TaskStatus::Completed))
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn a_manager_who_is_also_the_assignee_is_only_a_worker() {
    let fx = Fx::new().await;
    let both = fx.add_employee("Ada").await;
    let t = fx.task_with_criteria("t", &["works"]).await;
    fx.start(t.id, both).await;
    fx.svc
        .update_task(
            t.id,
            aai_tasks::TaskPatch {
                responsible_manager: Some(Some(both)),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(not_authorised(
        fx.svc
            .acting_as(Actor::Employee(both))
            .record_result(t.id, passing(1))
            .await
    ));
}
