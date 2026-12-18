//! Task creation, reference validation and initial status.

use super::*;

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
