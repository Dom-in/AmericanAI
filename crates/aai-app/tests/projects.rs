//! Projects as the desktop shows them: list with progress, detail with
//! milestones and tasks, owner edits. In-memory database, no model needed.

use aai_app::{AppCore, NewProjectMilestone};
use aai_core::CoreError;
use aai_org::NewCompany;
use aai_tasks::{NewProject, NewTask, ProjectPatch, ProjectStatus, TaskStatus, Transition};

#[tokio::test]
async fn a_project_lists_its_progress_milestones_and_tasks() {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    let other = core
        .org
        .create_company(NewCompany::named("Elsewhere"))
        .await
        .unwrap()
        .id;

    assert!(
        core.projects_overview(company).await.unwrap().is_empty(),
        "a new company has no projects"
    );

    let mut new = NewProject::new(company, "Website relaunch");
    new.objectives = vec!["Ship the new site".into()];
    let project = core.owner_tasks().create_project(new).await.unwrap();
    core.owner_tasks()
        .create_project(NewProject::new(other, "Not ours"))
        .await
        .unwrap();

    // A project without tasks has nothing to measure: no completion at all, not 0%.
    let rows = core.projects_overview(company).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].project.id, project.id);
    assert_eq!(rows[0].progress.counts.total, 0);
    assert!(rows[0].progress.completion.is_none());

    let milestone = core
        .add_project_milestone(
            project.id,
            NewProjectMilestone {
                name: "Beta".into(),
                description: "Usable by testers".into(),
                due_date: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(milestone.project, Some(project.id));
    let blank = core
        .add_project_milestone(
            project.id,
            NewProjectMilestone {
                name: "  ".into(),
                description: String::new(),
                due_date: None,
            },
        )
        .await;
    assert!(matches!(blank, Err(CoreError::Invalid(_))), "{blank:?}");

    let mut task = NewTask::new(company, "Design the home page");
    task.project = Some(project.id);
    task.milestone = Some(milestone.id);
    let task = core.owner_tasks().create_task(task).await.unwrap();
    let mut loose = NewTask::new(company, "Unrelated chore");
    loose.status = Some(TaskStatus::Ready);
    core.owner_tasks().create_task(loose).await.unwrap();

    let view = core.project_view(project.id).await.unwrap();
    assert_eq!(view.dashboard.project.name, "Website relaunch");
    assert_eq!(
        view.tasks.iter().map(|t| t.id).collect::<Vec<_>>(),
        vec![task.id],
        "only the project's own tasks"
    );
    assert_eq!(view.dashboard.milestones.len(), 1);
    assert_eq!(view.dashboard.milestones[0].counts.total, 1);
    assert_eq!(view.dashboard.progress.counts.total, 1);

    // Owner edits and status changes go through the task engine's rules.
    let renamed = core
        .owner_tasks()
        .update_project(
            project.id,
            ProjectPatch {
                name: Some("Relaunch".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(renamed.name, "Relaunch");
    let active = core
        .owner_tasks()
        .set_project_status(project.id, ProjectStatus::Active)
        .await
        .unwrap();
    assert_eq!(active.status, ProjectStatus::Active);
    let early = core
        .owner_tasks()
        .set_project_status(project.id, ProjectStatus::Completed)
        .await;
    assert!(
        matches!(early.map_err(CoreError::from), Err(CoreError::Conflict(_))),
        "completion is computed, not claimed"
    );

    core.owner_tasks()
        .transition(task.id, Transition::to(TaskStatus::Cancelled))
        .await
        .unwrap();
    let rows = core.projects_overview(company).await.unwrap();
    assert_eq!(rows[0].progress.counts.cancelled, 1);
}

#[tokio::test]
async fn an_unknown_project_or_company_is_not_found() {
    let core = AppCore::open_in_memory().await.unwrap();
    let missing = aai_core::id::ProjectId::new();
    assert!(matches!(
        core.project_view(missing).await,
        Err(CoreError::NotFound { .. })
    ));
    let none = NewProjectMilestone {
        name: "M".into(),
        description: String::new(),
        due_date: None,
    };
    assert!(matches!(
        core.add_project_milestone(missing, none).await,
        Err(CoreError::NotFound { .. })
    ));
    assert!(matches!(
        core.projects_overview(aai_core::id::CompanyId::new()).await,
        Err(CoreError::NotFound { .. })
    ));
}
