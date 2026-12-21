//! The roadmap.

use super::*;

#[tokio::test]
async fn the_roadmap_groups_milestones_into_phases_with_counts() {
    let fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let project = active_project(&fx, "Product").await;
    let milestone = |name: &str, phase: Option<&str>, order: i64| NewMilestone {
        project: Some(project.id),
        phase: phase.map(str::to_string),
        order: Some(order),
        ..NewMilestone::new(fx.company, name)
    };
    let m1 = fx
        .svc
        .create_milestone(milestone("Foundations", Some("Phase 1"), 10))
        .await
        .unwrap();
    let m2 = fx
        .svc
        .create_milestone(milestone("Beta", Some("Phase 2"), 20))
        .await
        .unwrap();
    let m3 = fx
        .svc
        .create_milestone(milestone("Hardening", Some("Phase 1"), 30))
        .await
        .unwrap();
    let loose = fx
        .svc
        .create_milestone(milestone("Someday", None, 40))
        .await
        .unwrap();
    let task = |title: &str, m: Option<aai_tasks::MilestoneId>, category: TaskCategory| NewTask {
        project: Some(project.id),
        milestone: m,
        category: Some(category),
        ..fx.new_task(title)
    };
    let t1 = fx
        .svc
        .create_task(task("schema", Some(m1.id), TaskCategory::Infrastructure))
        .await
        .unwrap();
    let t2 = fx
        .svc
        .create_task(task("storage", Some(m1.id), TaskCategory::Feature))
        .await
        .unwrap();
    let t3 = fx
        .svc
        .create_task(task("beta signup", Some(m2.id), TaskCategory::Feature))
        .await
        .unwrap();
    let t4 = fx
        .svc
        .create_task(task("fuzzing", Some(m3.id), TaskCategory::Testing))
        .await
        .unwrap();
    let t5 = fx
        .svc
        .create_task(task("unplanned bug", None, TaskCategory::Bug))
        .await
        .unwrap();
    let elsewhere = fx.task("not in the project").await;
    fx.finish(t1.id, who).await;
    fx.finish(t2.id, who).await;
    fx.start(t3.id, who).await;
    // Manual order shows through: fuzzing is the only task of M3 anyway, so
    // reorder inside M1 instead.
    fx.svc
        .reorder(t2.id, aai_tasks::Placement::Before(t1.id))
        .await
        .unwrap();

    let roadmap = fx.svc.roadmap(fx.company, Some(project.id)).await.unwrap();
    assert_eq!(roadmap.project, Some(project.id));
    let phases: Vec<Option<&str>> = roadmap.phases.iter().map(|p| p.phase.as_deref()).collect();
    assert_eq!(phases, vec![Some("Phase 1"), Some("Phase 2"), None]);

    let phase1 = &roadmap.phases[0];
    let names: Vec<&str> = phase1
        .milestones
        .iter()
        .map(|m| m.milestone.name.as_str())
        .collect();
    assert_eq!(names, ["Foundations", "Hardening"]);
    assert_eq!(phase1.milestones_reached, 1);
    assert_eq!((phase1.counts.total, phase1.counts.completed), (3, 2));
    let foundations = &phase1.milestones[0];
    assert_eq!(foundations.milestone.status, MilestoneStatus::Reached);
    assert_eq!(foundations.completion.unwrap().percent, 100.0);
    assert_eq!(
        foundations.tasks.iter().map(|t| t.id).collect::<Vec<_>>(),
        vec![t2.id, t1.id],
        "tasks follow the manual order"
    );
    assert_eq!(foundations.tasks[0].category, TaskCategory::Feature);
    assert_eq!(foundations.tasks[0].status, TaskStatus::Completed);
    let hardening = &phase1.milestones[1];
    assert_eq!(hardening.milestone.status, MilestoneStatus::NotStarted);
    assert_eq!(hardening.tasks[0].id, t4.id);

    let phase2 = &roadmap.phases[1];
    assert_eq!(phase2.milestones[0].milestone.id, m2.id);
    assert_eq!(
        phase2.milestones[0].milestone.status,
        MilestoneStatus::InProgress
    );
    assert_eq!(phase2.milestones[0].tasks[0].assignee, Some(who));
    assert_eq!(phase2.completion.unwrap().percent, 0.0);

    // A milestone without tasks is listed, and measures nothing.
    let someday = &roadmap.phases[2].milestones[0];
    assert_eq!(someday.milestone.id, loose.id);
    assert_eq!(someday.milestone.status, MilestoneStatus::Empty);
    assert_eq!(someday.completion, None);
    assert_eq!(roadmap.phases[2].completion, None);

    assert_eq!(
        roadmap
            .unscheduled
            .tasks
            .iter()
            .map(|t| t.id)
            .collect::<Vec<_>>(),
        vec![t5.id]
    );
    assert_eq!((roadmap.counts.total, roadmap.counts.completed), (5, 2));
    assert_eq!(roadmap.completion.unwrap().percent, 40.0);

    // Company-wide: the task outside the project shows up as unscheduled.
    let whole = fx.svc.roadmap(fx.company, None).await.unwrap();
    assert_eq!(whole.counts.total, 6);
    assert!(whole.unscheduled.tasks.iter().any(|t| t.id == elsewhere.id));
    // The shape serialises for the UI.
    let v = serde_json::to_value(&roadmap).unwrap();
    assert_eq!(
        v["phases"][0]["milestones"][0]["tasks"][0]["status"],
        "completed"
    );
    assert_eq!(v["phases"][0]["phase"], "Phase 1");

    // Categories filter listings.
    let features = fx
        .svc
        .list_tasks(&TaskFilter::company(fx.company).with_category(TaskCategory::Feature))
        .await
        .unwrap();
    assert_eq!(titles(&features), ["storage", "beta signup"]);
    let bugs_or_tests = fx
        .svc
        .list_tasks(
            &TaskFilter::company(fx.company)
                .with_category(TaskCategory::Bug)
                .with_category(TaskCategory::Testing),
        )
        .await
        .unwrap();
    assert_eq!(titles(&bugs_or_tests), ["fuzzing", "unplanned bug"]);
    assert_eq!(elsewhere.category, TaskCategory::Other);
}
