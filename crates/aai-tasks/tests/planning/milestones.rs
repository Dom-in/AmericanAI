//! Milestones: reaching, reopening, validation and deletion.

use super::*;

#[tokio::test]
async fn a_milestone_is_reached_exactly_once_and_reopens_when_work_is_added() {
    let mut fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let project = active_project(&fx, "Launch").await;
    let m = fx
        .svc
        .create_milestone(NewMilestone {
            project: Some(project.id),
            phase: Some(" Phase 1 ".into()),
            description: "first usable build".into(),
            ..NewMilestone::new(fx.company, "Alpha")
        })
        .await
        .unwrap();
    assert_eq!(m.status, MilestoneStatus::Empty);
    assert_eq!(m.phase.as_deref(), Some("Phase 1"));
    let created = fx.drain_kind(EventKind::MilestoneCreated);
    assert_eq!(created.len(), 1);
    assert_eq!(created[0].payload["milestone_id"], json!(m.id));

    // Nothing to measure yet: neither 0% nor 100%.
    let empty = fx.svc.milestone_progress(m.id).await.unwrap();
    assert_eq!(empty.completion, None);
    assert_eq!(empty.counts.total, 0);

    let (company, project_id, milestone_id) = (fx.company, project.id, m.id);
    let mk = move |title: &str| NewTask {
        project: Some(project_id),
        milestone: Some(milestone_id),
        ..NewTask::new(company, title)
    };
    let a = fx.svc.create_task(mk("a")).await.unwrap();
    let b = fx.svc.create_task(mk("b")).await.unwrap();
    let c = fx.svc.create_task(mk("c")).await.unwrap();
    assert_eq!(a.milestone, Some(m.id));
    assert_eq!(
        fx.svc.get_milestone(m.id).await.unwrap().status,
        MilestoneStatus::NotStarted
    );

    fx.start(a.id, who).await;
    assert_eq!(
        fx.svc.get_milestone(m.id).await.unwrap().status,
        MilestoneStatus::InProgress
    );
    fx.finish(a.id, who).await;
    fx.svc.cancel(c.id, "descoped").await.unwrap();
    let half = fx.svc.milestone_progress(m.id).await.unwrap();
    let completion = half.completion.unwrap();
    assert_eq!(
        (completion.percent, completion.basis),
        (50.0, ProgressBasis::TaskCount),
        "the cancelled task is not work"
    );
    assert_eq!(half.milestone.reached_at, None);
    assert!(fx.drain_kind(EventKind::MilestoneReached).is_empty());

    // The last open task completes: reached, announced once.
    fx.finish(b.id, who).await;
    let reached = fx.drain_kind(EventKind::MilestoneReached);
    assert_eq!(reached.len(), 1);
    assert_eq!(reached[0].payload["milestone_id"], json!(m.id));
    assert_eq!(reached[0].payload["reach_count"], 1);
    assert_eq!(reached[0].payload["completed_tasks"], 2);
    let done = fx.svc.get_milestone(m.id).await.unwrap();
    assert_eq!(done.status, MilestoneStatus::Reached);
    assert!(done.reached_at.is_some());
    assert_eq!(
        (done.first_reached_at, done.reach_count),
        (done.reached_at, 1)
    );
    assert_eq!(
        fx.svc
            .milestone_progress(m.id)
            .await
            .unwrap()
            .completion
            .unwrap()
            .percent,
        100.0
    );

    // Later changes that leave it reached do not announce it again.
    fx.svc
        .update_milestone(
            m.id,
            MilestonePatch {
                name: Some("Alpha build".into()),
                due_date: Some(Some(chrono::Utc::now() - Duration::days(1))),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    fx.svc
        .update_task(
            a.id,
            TaskPatch {
                category: Some(TaskCategory::Feature),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(fx.drain_kind(EventKind::MilestoneReached).is_empty());
    let still = fx.svc.milestone_progress(m.id).await.unwrap();
    assert!(!still.overdue, "a reached milestone is not overdue");

    // New open work re-opens it; the first reach stays on record.
    let d = fx.svc.create_task(mk("d")).await.unwrap();
    let reopened = fx.svc.get_milestone(m.id).await.unwrap();
    assert_eq!(reopened.status, MilestoneStatus::InProgress);
    assert_eq!(reopened.reached_at, None);
    assert_eq!(
        (reopened.first_reached_at, reopened.reach_count),
        (done.first_reached_at, 1)
    );
    assert!(fx.svc.milestone_progress(m.id).await.unwrap().overdue);
    let events = fx.drain();
    assert!(events.iter().any(
        |e| e.kind == EventKind::ProjectUpdated && e.payload["change"] == "milestone_reopened"
    ));
    assert!(!events.iter().any(|e| e.kind == EventKind::MilestoneReached));

    // Completing it reaches the milestone a second time: one more event.
    fx.finish(d.id, who).await;
    let again = fx.drain_kind(EventKind::MilestoneReached);
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].payload["reach_count"], 2);
    let second = fx.svc.get_milestone(m.id).await.unwrap();
    assert_eq!(second.reach_count, 2);
    assert_eq!(second.first_reached_at, done.first_reached_at);

    // Detaching the open task that re-opened it restores the reach as well.
    let e = fx.svc.create_task(mk("e")).await.unwrap();
    assert_eq!(fx.svc.get_milestone(m.id).await.unwrap().reached_at, None);
    fx.svc
        .update_task(
            e.id,
            TaskPatch {
                milestone: Some(None),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        fx.svc.get_milestone(m.id).await.unwrap().status,
        MilestoneStatus::Reached
    );
    assert_eq!(fx.drain_kind(EventKind::MilestoneReached).len(), 1);
}

#[tokio::test]
async fn milestones_validate_their_tasks_and_can_be_deleted() {
    let fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let project = active_project(&fx, "P").await;
    let scoped = fx
        .svc
        .create_milestone(NewMilestone {
            project: Some(project.id),
            ..NewMilestone::new(fx.company, "Scoped")
        })
        .await
        .unwrap();
    let wide = fx
        .svc
        .create_milestone(NewMilestone::new(fx.company, "Company-wide"))
        .await
        .unwrap();
    assert!(scoped.order < wide.order, "new milestones go last");

    // A project milestone only takes that project's tasks.
    let err = fx
        .svc
        .create_task(NewTask {
            milestone: Some(scoped.id),
            ..fx.new_task("no project")
        })
        .await
        .unwrap_err();
    assert!(matches!(err, TaskError::Invalid(_)), "{err}");
    // Another company's milestone is off limits.
    let other = fx.add_company("Other").await;
    let foreign = fx
        .svc
        .create_milestone(NewMilestone::new(other, "Foreign"))
        .await
        .unwrap();
    let loose = fx.task("loose").await;
    let err = fx
        .svc
        .update_task(
            loose.id,
            TaskPatch {
                milestone: Some(Some(foreign.id)),
                ..Default::default()
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(err, TaskError::CrossCompany(_)), "{err}");
    assert!(matches!(
        fx.svc
            .create_milestone(NewMilestone::new(fx.company, "   "))
            .await
            .unwrap_err(),
        TaskError::Invalid(_)
    ));

    // Finished work can still be filed under a milestone, but not rewritten.
    fx.finish(loose.id, who).await;
    let filed = fx
        .svc
        .update_task(
            loose.id,
            TaskPatch {
                milestone: Some(Some(wide.id)),
                category: Some(TaskCategory::Research),
                responsible_manager: Some(Some(who)),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        (filed.milestone, filed.category, filed.responsible_manager),
        (Some(wide.id), TaskCategory::Research, Some(who))
    );
    assert_eq!(fx.svc.get_task(loose.id).await.unwrap(), filed);
    // Filing a completed task under an empty milestone reaches it.
    assert_eq!(
        fx.svc.get_milestone(wide.id).await.unwrap().status,
        MilestoneStatus::Reached
    );
    assert!(matches!(
        fx.svc
            .update_task(
                loose.id,
                TaskPatch {
                    title: Some("rewritten".into()),
                    ..Default::default()
                }
            )
            .await
            .unwrap_err(),
        TaskError::Conflict(_)
    ));

    let listed = fx.svc.list_milestones(fx.company, None).await.unwrap();
    assert_eq!(
        listed.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(),
        ["Scoped", "Company-wide"]
    );
    assert_eq!(
        fx.svc
            .list_milestones(fx.company, Some(project.id))
            .await
            .unwrap()
            .len(),
        1
    );

    // Deleting a milestone keeps its tasks.
    fx.svc.delete_milestone(wide.id).await.unwrap();
    assert_eq!(fx.svc.get_task(loose.id).await.unwrap().milestone, None);
    assert!(matches!(
        fx.svc.get_milestone(wide.id).await.unwrap_err(),
        TaskError::NotFound { .. }
    ));
}
