//! Task updates, listing, detail and tree queries, and assignment.

use super::*;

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
