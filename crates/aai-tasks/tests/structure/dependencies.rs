//! Dependencies, cycles, parents and subtasks.

use super::*;

#[tokio::test]
async fn dependency_cycles_are_rejected_with_a_readable_path() {
    let mut fx = Fx::new().await;
    let a = fx.task("A").await;
    let b = fx.task("B").await;
    let c = fx.task("C").await;
    let d = fx.task("D").await;

    // Self.
    match fx.svc.add_dependency(a.id, a.id).await.unwrap_err() {
        TaskError::DependencyCycle { path, rendered } => {
            assert_eq!(path, vec![a.id, a.id]);
            assert_eq!(rendered, "\"A\" -> \"A\"");
        }
        other => panic!("unexpected {other}"),
    }

    // Two-cycle.
    fx.svc.add_dependency(a.id, b.id).await.unwrap();
    match fx.svc.add_dependency(b.id, a.id).await.unwrap_err() {
        TaskError::DependencyCycle { path, rendered } => {
            assert_eq!(path, vec![b.id, a.id, b.id]);
            assert_eq!(rendered, "\"B\" -> \"A\" -> \"B\"");
        }
        other => panic!("unexpected {other}"),
    }

    // Long cycle: A -> B -> C -> D, then D -> A.
    fx.svc.add_dependency(b.id, c.id).await.unwrap();
    fx.svc.add_dependency(c.id, d.id).await.unwrap();
    let err = fx.svc.add_dependency(d.id, a.id).await.unwrap_err();
    assert_eq!(
        err.to_string(),
        "dependency cycle: \"D\" -> \"A\" -> \"B\" -> \"C\" -> \"D\""
    );
    assert_eq!(CoreError::from(err).code(), "conflict");

    // Nothing from the rejected attempts was stored.
    assert!(
        fx.svc
            .task_detail(d.id)
            .await
            .unwrap()
            .dependencies
            .is_empty()
    );
    let graph = fx.svc.dependency_graph(fx.company).await.unwrap();
    assert_eq!(graph.topological_order(), vec![d.id, c.id, b.id, a.id]);
    assert_eq!(graph.transitive_blockers(a.id), vec![b.id, c.id, d.id]);

    // Adding an existing edge is a silent no-op.
    fx.drain();
    fx.svc.add_dependency(a.id, b.id).await.unwrap();
    assert!(fx.drain().is_empty());
}

#[tokio::test]
async fn dependency_edits_respect_company_and_task_state() {
    let fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let other = fx.add_company("Other").await;
    let foreign = fx
        .svc
        .create_task(NewTask::new(other, "foreign"))
        .await
        .unwrap();
    let open = fx.task("open").await;
    let done = fx.task("done").await;
    fx.finish(done.id, who).await;

    let t = fx.task("t").await;
    assert!(matches!(
        fx.svc.add_dependency(t.id, foreign.id).await.unwrap_err(),
        TaskError::CrossCompany(_)
    ));
    assert!(matches!(
        fx.svc
            .add_dependency(t.id, TaskId::new())
            .await
            .unwrap_err(),
        TaskError::NotFound { .. }
    ));

    // A Ready task that gains an unfinished dependency is no longer ready.
    fx.go(t.id, TaskStatus::Ready).await;
    let t = fx.svc.add_dependency(t.id, open.id).await.unwrap();
    assert_eq!(t.status, TaskStatus::Planned);

    // Work in flight may only gain dependencies that are already complete.
    let busy = fx.task("busy").await;
    fx.start(busy.id, who).await;
    assert!(matches!(
        fx.svc.add_dependency(busy.id, open.id).await.unwrap_err(),
        TaskError::Conflict(_)
    ));
    assert_eq!(
        fx.svc
            .add_dependency(busy.id, done.id)
            .await
            .unwrap()
            .status,
        TaskStatus::InProgress
    );

    // Finished tasks are frozen.
    assert!(matches!(
        fx.svc.add_dependency(done.id, open.id).await.unwrap_err(),
        TaskError::Conflict(_)
    ));
}

#[tokio::test]
async fn parent_cannot_complete_while_subtasks_are_open() {
    let fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let parent = fx.task("epic").await;
    let child_a = fx
        .svc
        .create_task(NewTask {
            parent: Some(parent.id),
            ..fx.new_task("part a")
        })
        .await
        .unwrap();
    let child_b = fx
        .svc
        .create_task(NewTask {
            parent: Some(parent.id),
            ..fx.new_task("part b")
        })
        .await
        .unwrap();
    fx.start(parent.id, who).await;

    match fx.svc.complete(parent.id, passing(0)).await.unwrap_err() {
        TaskError::OpenSubtasks { task, open } => {
            assert_eq!((task, open), (parent.id, vec![child_a.id, child_b.id]))
        }
        other => panic!("unexpected {other}"),
    }
    fx.finish(child_a.id, who).await;
    // A failed subtask is still open: it may be retried.
    fx.start(child_b.id, who).await;
    fx.svc
        .transition(
            child_b.id,
            Transition::to(TaskStatus::Failed).with_reason("flaky"),
        )
        .await
        .unwrap();
    assert!(matches!(
        fx.svc.complete(parent.id, passing(0)).await.unwrap_err(),
        TaskError::OpenSubtasks { .. }
    ));

    fx.svc
        .cancel(child_b.id, "not needed after all")
        .await
        .unwrap();
    assert_eq!(
        fx.svc
            .complete(parent.id, passing(0))
            .await
            .unwrap()
            .task
            .status,
        TaskStatus::Completed
    );

    // No new subtasks under a finished parent.
    let err = fx
        .svc
        .create_task(NewTask {
            parent: Some(parent.id),
            ..fx.new_task("late")
        })
        .await
        .unwrap_err();
    assert!(matches!(err, TaskError::Conflict(_)), "{err}");
}

#[tokio::test]
async fn cancelling_a_parent_cancels_its_open_subtree() {
    let mut fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let parent = fx.task("epic").await;
    let child = fx
        .svc
        .create_task(NewTask {
            parent: Some(parent.id),
            ..fx.new_task("child")
        })
        .await
        .unwrap();
    let grandchild = fx
        .svc
        .create_task(NewTask {
            parent: Some(child.id),
            ..fx.new_task("grandchild")
        })
        .await
        .unwrap();
    let finished = fx
        .svc
        .create_task(NewTask {
            parent: Some(parent.id),
            ..fx.new_task("finished child")
        })
        .await
        .unwrap();
    fx.finish(finished.id, who).await;
    let sibling_dep = fx
        .svc
        .create_task(NewTask {
            parent: Some(parent.id),
            dependencies: vec![child.id],
            ..fx.new_task("needs child")
        })
        .await
        .unwrap();
    let outsider = fx
        .task_depending_on("outside, needs grandchild", &[grandchild.id])
        .await;
    fx.drain();

    let outcome = fx.svc.cancel(parent.id, "strategy changed").await.unwrap();
    let mut cancelled = outcome.affected(TaskStatus::Cancelled);
    cancelled.sort();
    assert_eq!(cancelled, vec![child.id, grandchild.id, sibling_dep.id]);
    assert_eq!(
        outcome.affected(TaskStatus::Blocked),
        vec![outsider.id],
        "work outside the tree is blocked, not cancelled"
    );
    assert_eq!(
        fx.status(finished.id).await,
        TaskStatus::Completed,
        "finished work stays finished"
    );

    let g = fx.svc.get_task(grandchild.id).await.unwrap();
    let reason = g.status_reason.unwrap();
    assert_eq!(reason.source, ReasonSource::Parent);
    assert!(
        reason.message.contains("\"child\" was cancelled"),
        "{}",
        reason.message
    );
    // One event for the parent, three for the subtree, one for the outsider.
    assert_eq!(fx.drain_kind(EventKind::TaskStatusChanged).len(), 5);
}

#[tokio::test]
async fn subtasks_inherit_the_project_and_cannot_depend_on_ancestors() {
    let fx = Fx::new().await;
    let p = fx
        .svc
        .create_project(NewProject::new(fx.company, "P"))
        .await
        .unwrap();
    let q = fx
        .svc
        .create_project(NewProject::new(fx.company, "Q"))
        .await
        .unwrap();
    let parent = fx
        .svc
        .create_task(NewTask {
            project: Some(p.id),
            ..fx.new_task("parent")
        })
        .await
        .unwrap();
    let child = fx
        .svc
        .create_task(NewTask {
            parent: Some(parent.id),
            ..fx.new_task("child")
        })
        .await
        .unwrap();
    assert_eq!(child.project, Some(p.id));

    let err = fx
        .svc
        .create_task(NewTask {
            parent: Some(parent.id),
            project: Some(q.id),
            ..fx.new_task("x")
        })
        .await
        .unwrap_err();
    assert!(matches!(err, TaskError::Invalid(_)), "{err}");

    // A descendant depending on an ancestor could never start: the ancestor waits for it.
    let err = fx
        .svc
        .create_task(NewTask {
            parent: Some(child.id),
            dependencies: vec![parent.id],
            ..fx.new_task("x")
        })
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("cannot depend on its ancestor"),
        "{err}"
    );
    let err = fx
        .svc
        .add_dependency(child.id, parent.id)
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("cannot depend on its ancestor"),
        "{err}"
    );
    // The other direction is merely redundant and allowed.
    fx.svc.add_dependency(parent.id, child.id).await.unwrap();
}
