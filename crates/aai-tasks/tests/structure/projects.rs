//! Project lifecycle and computed completion.

use super::*;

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
