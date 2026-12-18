//! Custom columns, phases and the manual order.

use super::*;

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
