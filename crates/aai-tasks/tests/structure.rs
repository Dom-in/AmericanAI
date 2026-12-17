//! Projects, task creation and editing, dependency edits, subtasks and queries.

mod common;

use aai_core::id::{CompanyId, EmployeeId, ProjectId, TaskId};
use aai_core::{CoreError, EventKind};
use aai_tasks::{
    NewProject, NewTask, Priority, ProjectPatch, ProjectStatus, ReasonSource, TaskError,
    TaskFilter, TaskPatch, TaskSpec, TaskStatus, Transition,
};
use chrono::{Duration, Utc};
use common::{Fx, passing};

#[tokio::test]
async fn project_lifecycle_publishes_events_and_validates() {
    let mut fx = Fx::new().await;
    let mut new = NewProject::new(fx.company, "  Launch website  ");
    new.objectives = vec!["Ship v1".into(), "Reach 1k signups".into()];
    let p = fx.svc.create_project(new).await.unwrap();
    assert_eq!(
        (p.name.as_str(), p.status),
        ("Launch website", ProjectStatus::Planning)
    );
    assert_eq!(
        fx.svc.get_project(p.id).await.unwrap(),
        p,
        "what is returned is exactly what is stored"
    );

    let created = fx.drain();
    assert_eq!(created.len(), 1);
    assert_eq!(created[0].kind, EventKind::ProjectCreated);
    assert_eq!(created[0].summary, "Created project \"Launch website\"");
    assert_eq!(created[0].payload["project_id"], serde_json::json!(p.id));
    assert_eq!(
        created[0].payload["company_id"],
        serde_json::json!(fx.company)
    );

    let patch = ProjectPatch {
        description: Some("Marketing site".into()),
        objectives: Some(vec!["Ship v2".into()]),
        ..Default::default()
    };
    let updated = fx.svc.update_project(p.id, patch).await.unwrap();
    assert_eq!(
        (updated.description.as_str(), updated.objectives.len()),
        ("Marketing site", 1)
    );
    assert_eq!(fx.drain_kind(EventKind::ProjectUpdated).len(), 1);
    // An empty patch changes nothing and says nothing.
    fx.svc
        .update_project(p.id, ProjectPatch::default())
        .await
        .unwrap();
    assert!(fx.drain().is_empty());

    let active = fx
        .svc
        .set_project_status(p.id, ProjectStatus::Active)
        .await
        .unwrap();
    assert_eq!(active.status, ProjectStatus::Active);
    let e = fx.drain();
    assert_eq!(
        (e[0].payload["from"].as_str(), e[0].payload["to"].as_str()),
        (Some("planning"), Some("active"))
    );

    // Validation.
    assert!(matches!(
        fx.svc
            .create_project(NewProject::new(fx.company, "   "))
            .await
            .unwrap_err(),
        TaskError::Invalid(_)
    ));
    let ghost = fx
        .svc
        .create_project(NewProject::new(CompanyId::new(), "x"))
        .await
        .unwrap_err();
    assert!(matches!(
        ghost,
        TaskError::NotFound {
            entity: "company",
            ..
        }
    ));
    let mut done_from_start = NewProject::new(fx.company, "x");
    done_from_start.status = Some(ProjectStatus::Completed);
    assert!(matches!(
        fx.svc.create_project(done_from_start).await.unwrap_err(),
        TaskError::Invalid(_)
    ));
    assert!(matches!(
        fx.svc.get_project(ProjectId::new()).await.unwrap_err(),
        TaskError::NotFound { .. }
    ));

    let other = fx.add_company("Other").await;
    fx.svc
        .create_project(NewProject::new(other, "Elsewhere"))
        .await
        .unwrap();
    assert_eq!(fx.svc.list_projects(fx.company).await.unwrap().len(), 1);
}

#[tokio::test]
async fn project_completion_is_computed_not_claimed() {
    let fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let mut new = NewProject::new(fx.company, "P");
    new.status = Some(ProjectStatus::Active);
    let p = fx.svc.create_project(new).await.unwrap();

    let err = fx
        .svc
        .set_project_status(p.id, ProjectStatus::Completed)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("no completed tasks"), "{err}");

    let a = fx
        .svc
        .create_task(NewTask {
            project: Some(p.id),
            ..fx.new_task("a")
        })
        .await
        .unwrap();
    let b = fx
        .svc
        .create_task(NewTask {
            project: Some(p.id),
            ..fx.new_task("b")
        })
        .await
        .unwrap();
    fx.finish(a.id, who).await;
    let err = fx
        .svc
        .set_project_status(p.id, ProjectStatus::Completed)
        .await
        .unwrap_err();
    assert!(
        matches!(err, TaskError::Conflict(_)) && err.to_string().contains("1 of its 2 task(s)"),
        "{err}"
    );

    fx.svc.cancel(b.id, "descoped").await.unwrap();
    assert_eq!(
        fx.svc
            .set_project_status(p.id, ProjectStatus::Completed)
            .await
            .unwrap()
            .status,
        ProjectStatus::Completed
    );

    // Completed projects take no new tasks until reopened; cancelled is final.
    let late = NewTask {
        project: Some(p.id),
        ..fx.new_task("late")
    };
    assert!(matches!(
        fx.svc.create_task(late.clone()).await.unwrap_err(),
        TaskError::Conflict(_)
    ));
    fx.svc
        .set_project_status(p.id, ProjectStatus::Active)
        .await
        .unwrap();
    fx.svc.create_task(late).await.unwrap();
    fx.svc
        .set_project_status(p.id, ProjectStatus::Cancelled)
        .await
        .unwrap();
    let err = fx
        .svc
        .set_project_status(p.id, ProjectStatus::Active)
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        TaskError::InvalidProjectTransition {
            from: ProjectStatus::Cancelled,
            to: ProjectStatus::Active
        }
    ));
}

#[tokio::test]
async fn created_task_roundtrips_and_publishes() {
    let mut fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let dept = fx.add_department("Engineering").await;
    let mut new = fx.new_task("  Implement login  ");
    new.description = "OAuth + password".into();
    new.priority = Priority::High;
    new.department = Some(dept);
    new.assignee = Some(who);
    new.status = Some(TaskStatus::Ready);
    new.deadline = Some(Utc::now() + Duration::days(3));
    new.spec = TaskSpec {
        kind: Some("rust_development".into()),
        acceptance_criteria: vec!["tests pass".into()],
        required_skills: vec!["rust".into()],
        required_tools: vec!["shell".into()],
        required_capabilities: vec!["tool_use".into()],
        estimated_effort: Some(5.0),
        budget_usd: Some(2.5),
        model_policy: Some(serde_json::json!({"tier": "strong"})),
        attachments: vec![aai_tasks::Attachment {
            name: "spec".into(),
            location: "docs/login.md".into(),
            media_type: None,
        }],
    };
    let t = fx.svc.create_task(new).await.unwrap();
    assert_eq!(t.title, "Implement login");
    assert_eq!(t.status, TaskStatus::Assigned, "ready + owner = assigned");
    assert_eq!(
        fx.svc.get_task(t.id).await.unwrap(),
        t,
        "every field survives storage, timestamps included"
    );

    let events = fx.drain();
    assert_eq!(
        events.iter().map(|e| e.kind).collect::<Vec<_>>(),
        vec![EventKind::TaskCreated, EventKind::TaskAssigned]
    );
    assert_eq!(events[0].payload["task_id"], serde_json::json!(t.id));
    assert_eq!(
        events[0].payload["company_id"],
        serde_json::json!(fx.company)
    );
    assert!(events[0].summary.contains("Implement login"));
}

#[tokio::test]
async fn task_creation_validates_every_reference() {
    let fx = Fx::new().await;
    let other = fx.add_company("Other").await;
    let foreign_task = fx
        .svc
        .create_task(NewTask::new(other, "foreign"))
        .await
        .unwrap();
    let foreign_employee = fx.add_employee_in(other, "Eve").await;
    let foreign_project = fx
        .svc
        .create_project(NewProject::new(other, "theirs"))
        .await
        .unwrap();
    let spec = |f: fn(&mut TaskSpec)| {
        let mut s = TaskSpec::default();
        f(&mut s);
        s
    };

    let cases: Vec<(&str, NewTask)> = vec![
        ("empty title", fx.new_task("  ")),
        ("unknown company", NewTask::new(CompanyId::new(), "x")),
        (
            "unknown project",
            NewTask {
                project: Some(ProjectId::new()),
                ..fx.new_task("x")
            },
        ),
        (
            "foreign project",
            NewTask {
                project: Some(foreign_project.id),
                ..fx.new_task("x")
            },
        ),
        (
            "unknown parent",
            NewTask {
                parent: Some(TaskId::new()),
                ..fx.new_task("x")
            },
        ),
        (
            "foreign parent",
            NewTask {
                parent: Some(foreign_task.id),
                ..fx.new_task("x")
            },
        ),
        (
            "unknown assignee",
            NewTask {
                assignee: Some(EmployeeId::new()),
                ..fx.new_task("x")
            },
        ),
        (
            "foreign assignee",
            NewTask {
                assignee: Some(foreign_employee),
                ..fx.new_task("x")
            },
        ),
        (
            "unknown dependency",
            NewTask {
                dependencies: vec![TaskId::new()],
                ..fx.new_task("x")
            },
        ),
        (
            "foreign dependency",
            NewTask {
                dependencies: vec![foreign_task.id],
                ..fx.new_task("x")
            },
        ),
        (
            "started status",
            NewTask {
                status: Some(TaskStatus::InProgress),
                ..fx.new_task("x")
            },
        ),
        (
            "negative effort",
            NewTask {
                spec: spec(|s| s.estimated_effort = Some(-1.0)),
                ..fx.new_task("x")
            },
        ),
        (
            "nan budget",
            NewTask {
                spec: spec(|s| s.budget_usd = Some(f64::NAN)),
                ..fx.new_task("x")
            },
        ),
        (
            "blank criterion",
            NewTask {
                spec: spec(|s| s.acceptance_criteria = vec![" ".into()]),
                ..fx.new_task("x")
            },
        ),
    ];
    for (name, new) in cases {
        let err = fx.svc.create_task(new).await.unwrap_err();
        let expected = if name.starts_with("unknown") {
            matches!(err, TaskError::NotFound { .. })
        } else if name.starts_with("foreign") {
            matches!(err, TaskError::CrossCompany(_))
        } else {
            matches!(err, TaskError::Invalid(_))
        };
        assert!(expected, "{name}: {err}");
        let code = CoreError::from(err).code();
        assert!(code == "not_found" || code == "invalid", "{name}: {code}");
    }
    assert!(
        fx.svc
            .list_tasks(&TaskFilter::company(fx.company))
            .await
            .unwrap()
            .is_empty(),
        "nothing was half-created"
    );
}

#[tokio::test]
async fn initial_status_follows_the_dependencies() {
    let fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let done = fx.task("done").await;
    fx.finish(done.id, who).await;
    let open = fx.task("open").await;
    let dead = fx.task("dead").await;
    fx.svc.cancel(dead.id, "no").await.unwrap();

    let ready = fx
        .task_depending_on("all deps complete", &[done.id, done.id])
        .await;
    assert_eq!(ready.status, TaskStatus::Ready);
    assert_eq!(
        fx.svc
            .task_detail(ready.id)
            .await
            .unwrap()
            .dependencies
            .len(),
        1,
        "duplicates collapse"
    );

    let mut wants_ready = fx.new_task("wants ready");
    wants_ready.status = Some(TaskStatus::Ready);
    wants_ready.dependencies = vec![done.id, open.id];
    let demoted = fx.svc.create_task(wants_ready).await.unwrap();
    assert_eq!(demoted.status, TaskStatus::Planned);
    assert_eq!(
        demoted.status_reason.unwrap().source,
        ReasonSource::Dependency
    );

    let blocked = fx.task_depending_on("on a dead end", &[dead.id]).await;
    assert_eq!(blocked.status, TaskStatus::Blocked);
    assert!(
        blocked
            .status_reason
            .unwrap()
            .message
            .contains("\"dead\" (cancelled)")
    );
}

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

#[tokio::test]
async fn update_task_edits_fields_and_freezes_finished_work() {
    let mut fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let dept = fx.add_department("Eng").await;
    let t = fx.task_with_criteria("t", &["a", "b"]).await;
    fx.drain();

    let deadline = Utc::now() + Duration::days(1);
    let patch = TaskPatch {
        title: Some("renamed".into()),
        priority: Some(Priority::Critical),
        deadline: Some(Some(deadline)),
        department: Some(Some(dept)),
        ..Default::default()
    };
    let updated = fx.svc.update_task(t.id, patch).await.unwrap();
    assert_eq!(
        (updated.title.as_str(), updated.priority, updated.department),
        ("renamed", Priority::Critical, Some(dept))
    );
    assert_eq!(fx.svc.get_task(t.id).await.unwrap(), updated);
    let events = fx.drain();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].payload["change"], "task_updated");
    assert_eq!(events[0].payload["task_id"], serde_json::json!(t.id));

    let cleared = fx
        .svc
        .update_task(
            t.id,
            TaskPatch {
                deadline: Some(None),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(cleared.deadline, None);

    // Criteria cannot be cut out from under recorded evidence.
    fx.start(t.id, who).await;
    fx.svc.record_result(t.id, passing(2)).await.unwrap();
    let shrink = TaskPatch {
        spec: Some(TaskSpec {
            acceptance_criteria: vec!["a".into()],
            ..Default::default()
        }),
        ..Default::default()
    };
    let err = fx.svc.update_task(t.id, shrink.clone()).await.unwrap_err();
    assert!(
        err.to_string().contains("does not fit the evidence"),
        "{err}"
    );

    fx.go(t.id, TaskStatus::Completed).await;
    assert!(matches!(
        fx.svc.update_task(t.id, shrink).await.unwrap_err(),
        TaskError::Conflict(_)
    ));
}

#[tokio::test]
async fn listing_detail_and_tree_queries() {
    let fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let dept = fx.add_department("Eng").await;
    let p = fx
        .svc
        .create_project(NewProject::new(fx.company, "P"))
        .await
        .unwrap();
    let root = fx
        .svc
        .create_task(NewTask {
            project: Some(p.id),
            department: Some(dept),
            ..fx.new_task("root")
        })
        .await
        .unwrap();
    let c1 = fx
        .svc
        .create_task(NewTask {
            parent: Some(root.id),
            ..fx.new_task("c1")
        })
        .await
        .unwrap();
    let c2 = fx
        .svc
        .create_task(NewTask {
            parent: Some(root.id),
            dependencies: vec![c1.id],
            ..fx.new_task("c2")
        })
        .await
        .unwrap();
    let g1 = fx
        .svc
        .create_task(NewTask {
            parent: Some(c1.id),
            ..fx.new_task("g1")
        })
        .await
        .unwrap();
    let loose = fx.task("loose").await;
    fx.start(loose.id, who).await;
    let other_company = fx.add_company("Other").await;
    fx.svc
        .create_task(NewTask::new(other_company, "elsewhere"))
        .await
        .unwrap();

    let list = async |f: TaskFilter| -> Vec<TaskId> {
        fx.svc
            .list_tasks(&f)
            .await
            .unwrap()
            .into_iter()
            .map(|t| t.id)
            .collect()
    };
    let company = TaskFilter::company(fx.company);
    assert_eq!(
        list(company.clone()).await,
        vec![root.id, c1.id, c2.id, g1.id, loose.id],
        "oldest first"
    );
    assert_eq!(
        list(TaskFilter::project(p.id)).await,
        vec![root.id, c1.id, c2.id, g1.id]
    );
    assert_eq!(
        list(company.clone().with_status(TaskStatus::InProgress)).await,
        vec![loose.id]
    );
    assert_eq!(
        list(
            company
                .clone()
                .with_status(TaskStatus::InProgress)
                .with_status(TaskStatus::Backlog)
        )
        .await
        .len(),
        5
    );
    assert_eq!(
        list(company.clone().with_assignee(who)).await,
        vec![loose.id]
    );
    assert_eq!(list(company.clone().unassigned()).await.len(), 4);
    assert_eq!(
        list(company.clone().with_department(dept)).await,
        vec![root.id]
    );
    assert_eq!(
        list(company.clone().with_parent(root.id)).await,
        vec![c1.id, c2.id]
    );
    assert_eq!(
        list(company.clone().top_level()).await,
        vec![root.id, loose.id]
    );
    assert_eq!(list(TaskFilter::default()).await.len(), 6);

    let detail = fx.svc.task_detail(c1.id).await.unwrap();
    assert_eq!(
        detail.dependents.iter().map(|d| d.id).collect::<Vec<_>>(),
        vec![c2.id]
    );
    assert_eq!(
        detail.subtasks.iter().map(|d| d.id).collect::<Vec<_>>(),
        vec![g1.id]
    );
    assert!(detail.dependencies.is_empty() && detail.blocking.is_empty());
    let detail = fx.svc.task_detail(c2.id).await.unwrap();
    assert_eq!(detail.dependencies[0].title, "c1");
    assert_eq!(detail.blocking, vec![c1.id]);

    let tree = fx.svc.subtask_tree(root.id).await.unwrap();
    assert_eq!(tree.size(), 4);
    assert_eq!(
        tree.children.iter().map(|n| n.task.id).collect::<Vec<_>>(),
        vec![c1.id, c2.id]
    );
    assert_eq!(tree.children[0].children[0].task.id, g1.id);
    assert!(tree.children[1].children.is_empty());
    assert_eq!(fx.svc.subtask_tree(loose.id).await.unwrap().size(), 1);
}

#[tokio::test]
async fn assignment_validates_the_employee() {
    let fx = Fx::new().await;
    let other = fx.add_company("Other").await;
    let stranger = fx.add_employee_in(other, "Eve").await;
    let t = fx.task("t").await;
    assert!(matches!(
        fx.svc.assign(t.id, EmployeeId::new()).await.unwrap_err(),
        TaskError::NotFound {
            entity: "employee",
            ..
        }
    ));
    assert!(matches!(
        fx.svc.assign(t.id, stranger).await.unwrap_err(),
        TaskError::CrossCompany(_)
    ));
    assert_eq!(fx.svc.get_task(t.id).await.unwrap().assignee, None);
}
