//! Milestones and the roadmap, search, filters and saved views, reporting,
//! and the task timeline.

mod common;

use aai_core::id::{EmployeeId, TaskId};
use aai_core::{Event, EventKind};
use aai_tasks::{
    Actor, FailureCategory, FailureInfo, MilestonePatch, MilestoneStatus, NewMilestone, NewProject,
    NewSavedView, NewTask, Priority, ProgressBasis, ProjectStatus, ReportRange, SavedViewPatch,
    SearchBackend, SortKey, TaskCategory, TaskError, TaskFilter, TaskPatch, TaskSort, TaskStatus,
    TimelineSource, Transition, ViewLayout,
};
use chrono::Duration;
use common::{Fx, passing};
use serde_json::json;

async fn active_project(fx: &Fx, name: &str) -> aai_tasks::Project {
    fx.svc
        .create_project(NewProject {
            status: Some(ProjectStatus::Active),
            ..NewProject::new(fx.company, name)
        })
        .await
        .unwrap()
}

fn titles(tasks: &[aai_tasks::Task]) -> Vec<&str> {
    tasks.iter().map(|t| t.title.as_str()).collect()
}

// ------------------------------------------------------------- milestones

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
        category,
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

// ------------------------------------------------------- search and views

#[tokio::test]
async fn search_uses_fts5_and_survives_hostile_input() {
    let fx = Fx::new().await;
    let mk = |title: &str, description: &str| NewTask {
        description: description.into(),
        ..fx.new_task(title)
    };
    let docs = fx
        .svc
        .create_task(mk("Write onboarding docs", "explain the login flow"))
        .await
        .unwrap();
    let login = fx
        .svc
        .create_task(NewTask {
            priority: Priority::High,
            ..mk(
                "Fix login redirect loop",
                "users bounce between pages after signing in",
            )
        })
        .await
        .unwrap();
    fx.svc
        .create_task(mk("Database migration", "move to the new schema"))
        .await
        .unwrap();
    let other = fx.add_company("Other").await;
    fx.svc
        .create_task(NewTask::new(other, "login for another company"))
        .await
        .unwrap();
    let all = TaskFilter::default();
    let relevance = TaskSort::by(SortKey::Relevance);

    // The bundled SQLite has FTS5; the index is built over existing tasks.
    assert_eq!(fx.svc.search_backend().await.unwrap(), SearchBackend::Fts5);
    let hits = fx
        .svc
        .search_tasks(fx.company, "login", &all, relevance)
        .await
        .unwrap();
    assert_eq!(
        titles(&hits),
        ["Fix login redirect loop", "Write onboarding docs"],
        "title matches rank above description matches; other companies never appear"
    );
    // Prefixes match, words are ANDed, case is ignored.
    let hits = fx
        .svc
        .search_tasks(fx.company, "ONBOARD", &all, relevance)
        .await
        .unwrap();
    assert_eq!(titles(&hits), ["Write onboarding docs"]);
    let hits = fx
        .svc
        .search_tasks(fx.company, "login docs", &all, relevance)
        .await
        .unwrap();
    assert_eq!(titles(&hits), ["Write onboarding docs"]);
    assert!(
        fx.svc
            .search_tasks(fx.company, "kubernetes", &all, relevance)
            .await
            .unwrap()
            .is_empty()
    );
    // Filters narrow a search; another sort key reorders the matches.
    let high = TaskFilter::default().with_priority(Priority::High);
    let hits = fx
        .svc
        .search_tasks(fx.company, "login", &high, relevance)
        .await
        .unwrap();
    assert_eq!(titles(&hits), ["Fix login redirect loop"]);
    let hits = fx
        .svc
        .search_tasks(fx.company, "login", &all, TaskSort::by(SortKey::Created))
        .await
        .unwrap();
    assert_eq!(
        titles(&hits),
        ["Write onboarding docs", "Fix login redirect loop"]
    );
    // A blank query is just the filter.
    assert_eq!(
        fx.svc
            .search_tasks(fx.company, "   ", &all, relevance)
            .await
            .unwrap()
            .len(),
        3
    );

    // The index follows edits and new tasks.
    fx.svc
        .update_task(
            login.id,
            TaskPatch {
                title: Some("Fix signin redirect loop".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let hits = fx
        .svc
        .search_tasks(fx.company, "login", &all, relevance)
        .await
        .unwrap();
    assert_eq!(hits.iter().map(|t| t.id).collect::<Vec<_>>(), vec![docs.id]);
    let fresh = fx
        .svc
        .create_task(mk("Rotate API keys", "quarterly"))
        .await
        .unwrap();
    let hits = fx
        .svc
        .search_tasks(fx.company, "rotate", &all, relevance)
        .await
        .unwrap();
    assert_eq!(
        hits.iter().map(|t| t.id).collect::<Vec<_>>(),
        vec![fresh.id]
    );

    // Punctuation-only queries cannot be FTS queries; they match literally.
    let urgent = fx
        .svc
        .create_task(mk("Urgent !!!", "c++ & c# build"))
        .await
        .unwrap();
    let hits = fx
        .svc
        .search_tasks(fx.company, "!!!", &all, relevance)
        .await
        .unwrap();
    assert_eq!(
        hits.iter().map(|t| t.id).collect::<Vec<_>>(),
        vec![urgent.id]
    );

    // Nothing a user can type is an error, and nothing is executed.
    let long = "x ".repeat(5000);
    let hostile = [
        "\"",
        "\"unterminated",
        "'; DROP TABLE tasks; --",
        "NEAR(",
        "login AND",
        "OR",
        "NOT",
        "*",
        "login*",
        "^login",
        "-login",
        "title:login",
        "{title description}: login",
        "(((",
        ")))",
        "a\"b\"c",
        "\\",
        "%_%",
        "\u{0}\u{1}\u{7f}",
        "\u{202e}login",
        "ünïcödé 日本語 🚀",
        "' OR '1'='1",
        "login + docs",
        "\"login\" NEAR/2 \"docs\"",
        long.as_str(),
    ];
    for query in hostile {
        let result = fx
            .svc
            .search_tasks(fx.company, query, &all, relevance)
            .await;
        assert!(result.is_ok(), "query {query:?} failed: {:?}", result.err());
        // The same text as a plain list filter is equally harmless.
        let listed = fx
            .svc
            .list_tasks(&TaskFilter::company(fx.company).with_text(query))
            .await;
        assert!(
            listed.is_ok(),
            "filter {query:?} failed: {:?}",
            listed.err()
        );
    }
    assert_eq!(
        fx.svc
            .list_tasks(&TaskFilter::company(fx.company))
            .await
            .unwrap()
            .len(),
        5,
        "the tasks table is intact"
    );
    // Operators typed by a user are searched as words, not obeyed.
    let hits = fx
        .svc
        .search_tasks(fx.company, "login OR migration", &all, relevance)
        .await
        .unwrap();
    assert!(hits.is_empty(), "OR is just another word that must match");
}

#[tokio::test]
async fn filters_and_sorts_cover_the_list_views() {
    let fx = Fx::with_manual_clock().await;
    let who = fx.add_employee("Ada").await;
    let manager = fx.add_employee("Grace").await;
    let m = fx
        .svc
        .create_milestone(NewMilestone::new(fx.company, "M"))
        .await
        .unwrap();
    let now = fx.time();
    let late = fx
        .svc
        .create_task(NewTask {
            priority: Priority::Critical,
            deadline: Some(now - Duration::days(2)),
            milestone: Some(m.id),
            responsible_manager: Some(manager),
            category: TaskCategory::Bug,
            ..fx.new_task("b late critical")
        })
        .await
        .unwrap();
    let soon = fx
        .svc
        .create_task(NewTask {
            priority: Priority::Low,
            deadline: Some(now + Duration::days(1)),
            ..fx.new_task("C soon low")
        })
        .await
        .unwrap();
    let dep = fx
        .svc
        .create_task(NewTask {
            priority: Priority::High,
            ..fx.new_task("a dependency 100% done_now")
        })
        .await
        .unwrap();
    let gated = fx
        .task_depending_on("d gated 100 percent doneXnow", &[dep.id])
        .await;
    let svc = &fx.svc;
    let company_id = fx.company;
    let company = || TaskFilter::company(company_id);
    let list = |f: TaskFilter| async move { svc.list_tasks(&f).await.unwrap() };

    assert_eq!(
        titles(
            &list(
                company()
                    .with_priority(Priority::Critical)
                    .with_priority(Priority::High)
            )
            .await
        ),
        ["b late critical", "a dependency 100% done_now"]
    );
    assert_eq!(
        titles(&list(company().with_milestone(m.id)).await),
        ["b late critical"]
    );
    assert_eq!(list(company().without_milestone()).await.len(), 3);
    assert_eq!(
        titles(&list(company().with_responsible_manager(manager)).await),
        ["b late critical"]
    );
    assert_eq!(
        titles(&list(company().with_blockers(true)).await),
        [gated.title.as_str()]
    );
    assert_eq!(list(company().with_blockers(false)).await.len(), 3);

    // Overdue is judged against the service clock, and finished work is never overdue.
    assert_eq!(
        titles(&list(company().overdue()).await),
        ["b late critical"]
    );
    fx.advance(Duration::days(3));
    assert_eq!(
        titles(&list(company().overdue()).await),
        ["b late critical", "C soon low"]
    );
    fx.finish(late.id, who).await;
    assert_eq!(titles(&list(company().overdue()).await), ["C soon low"]);

    // LIKE wildcards in the text are literal characters.
    assert_eq!(
        titles(&list(company().with_text("100%")).await),
        ["a dependency 100% done_now"]
    );
    assert_eq!(
        titles(&list(company().with_text("DONE_NOW")).await),
        ["a dependency 100% done_now"]
    );
    assert_eq!(list(company().with_text("100")).await.len(), 2);

    let sorted = |sort: TaskSort| async move {
        svc.list_tasks_sorted(&TaskFilter::company(company_id), sort)
            .await
            .unwrap()
            .into_iter()
            .map(|t| t.title.chars().next().unwrap())
            .collect::<String>()
    };
    assert_eq!(sorted(TaskSort::default()).await, "bCad");
    assert_eq!(
        sorted(TaskSort::by(SortKey::Created).descending()).await,
        "daCb"
    );
    assert_eq!(
        sorted(TaskSort::by(SortKey::Priority).descending()).await,
        "badC"
    );
    assert_eq!(sorted(TaskSort::by(SortKey::Title)).await, "abCd");
    // Undated tasks come last in both directions.
    assert_eq!(sorted(TaskSort::by(SortKey::Deadline)).await, "bCad");
    assert_eq!(
        sorted(TaskSort::by(SortKey::Deadline).descending()).await,
        "Cbad"
    );
    assert_eq!(sorted(TaskSort::by(SortKey::Rank)).await, "bCad");
    let _ = soon;
}

#[tokio::test]
async fn saved_views_persist_filter_sort_and_layout() {
    let fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    for (title, priority) in [
        ("alpha bug", Priority::High),
        ("beta bug", Priority::Critical),
        ("gamma chore", Priority::Low),
    ] {
        fx.svc
            .create_task(NewTask {
                priority,
                category: if title.contains("bug") {
                    TaskCategory::Bug
                } else {
                    TaskCategory::Other
                },
                ..fx.new_task(title)
            })
            .await
            .unwrap();
    }
    let other = fx.add_company("Other").await;
    fx.svc
        .create_task(NewTask {
            category: TaskCategory::Bug,
            ..NewTask::new(other, "someone else's bug")
        })
        .await
        .unwrap();

    let view = fx
        .svc
        .create_saved_view(NewSavedView {
            company: fx.company,
            name: " Open bugs ".into(),
            // A filter that forgets the company cannot leak across companies.
            filter: TaskFilter::default()
                .with_category(TaskCategory::Bug)
                .with_status(TaskStatus::Backlog),
            sort: TaskSort::by(SortKey::Priority).descending(),
            layout: ViewLayout::Board,
        })
        .await
        .unwrap();
    assert_eq!(view.name, "Open bugs");
    assert_eq!(view.filter.company, Some(fx.company));
    assert_eq!(fx.svc.get_saved_view(view.id).await.unwrap(), view);
    assert_eq!(
        titles(&fx.svc.run_saved_view(view.id).await.unwrap()),
        ["beta bug", "alpha bug"]
    );
    let err = fx
        .svc
        .create_saved_view(NewSavedView {
            company: fx.company,
            name: "open BUGS".into(),
            filter: TaskFilter::default(),
            sort: TaskSort::default(),
            layout: ViewLayout::List,
        })
        .await
        .unwrap_err();
    assert!(matches!(err, TaskError::Conflict(_)), "{err}");

    // Every layout round-trips, and a view with text runs as a search.
    for layout in ViewLayout::ALL {
        let updated = fx
            .svc
            .update_saved_view(
                view.id,
                SavedViewPatch {
                    layout: Some(layout),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(updated.layout, layout);
    }
    let updated = fx
        .svc
        .update_saved_view(
            view.id,
            SavedViewPatch {
                name: Some("My work".into()),
                filter: Some(TaskFilter::default().with_text("alpha").with_assignee(who)),
                sort: Some(TaskSort::by(SortKey::Relevance)),
                layout: Some(ViewLayout::Calendar),
            },
        )
        .await
        .unwrap();
    assert_eq!(updated.filter.assignee, Some(who));
    assert!(fx.svc.run_saved_view(view.id).await.unwrap().is_empty());
    let mine = fx
        .svc
        .list_tasks(&TaskFilter::company(fx.company).with_text("alpha"))
        .await
        .unwrap();
    fx.svc.assign(mine[0].id, who).await.unwrap();
    assert_eq!(
        titles(&fx.svc.run_saved_view(view.id).await.unwrap()),
        ["alpha bug"]
    );

    let listed = fx.svc.list_saved_views(fx.company).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0], fx.svc.get_saved_view(view.id).await.unwrap());
    assert!(fx.svc.list_saved_views(other).await.unwrap().is_empty());
    fx.svc.delete_saved_view(view.id).await.unwrap();
    assert!(matches!(
        fx.svc.run_saved_view(view.id).await.unwrap_err(),
        TaskError::NotFound { .. }
    ));
}

// -------------------------------------------------------------- reporting

#[tokio::test]
async fn department_progress_flags_departments_that_are_behind() {
    let fx = Fx::with_manual_clock().await;
    let who = fx.add_employee("Ada").await;
    let eng = fx.add_department("Eng").await;
    let ops = fx.add_department("Ops").await;
    let design = fx.add_department("Design").await;
    let idle = fx.add_department("Idle").await;
    let mk = |title: &str, dept| NewTask {
        department: Some(dept),
        ..fx.new_task(title)
    };
    // Eng: one task past its deadline.
    fx.svc
        .create_task(NewTask {
            deadline: Some(fx.time() - Duration::days(1)),
            ..mk("late", eng)
        })
        .await
        .unwrap();
    fx.svc.create_task(mk("fine", eng)).await.unwrap();
    // Ops: most of the remaining work is stalled.
    for title in ["stuck 1", "stuck 2"] {
        let t = fx.svc.create_task(mk(title, ops)).await.unwrap();
        fx.svc
            .transition(
                t.id,
                Transition::to(TaskStatus::Blocked).with_reason("vendor outage"),
            )
            .await
            .unwrap();
    }
    fx.svc.create_task(mk("moving", ops)).await.unwrap();
    // Design: half done, nothing wrong.
    let d = fx.svc.create_task(mk("done", design)).await.unwrap();
    fx.finish(d.id, who).await;
    fx.svc.create_task(mk("next", design)).await.unwrap();
    fx.task("no department").await;

    let report = fx.svc.department_progress(fx.company).await.unwrap();
    assert_eq!(report.len(), 5, "four departments plus the unowned group");
    let of = |dept| {
        report
            .iter()
            .find(|r| r.department == dept)
            .unwrap()
            .clone()
    };
    let e = of(Some(eng));
    assert!(e.behind);
    assert_eq!((e.counts.total, e.overdue, e.blocked), (2, 1, 0));
    assert!(e.behind_reasons[0].contains("past their deadline"));
    let o = of(Some(ops));
    assert!(o.behind);
    assert_eq!((o.blocked, o.counts.remaining), (2, 3));
    assert!(o.behind_reasons[0].contains("2 of 3 remaining"));
    let ds = of(Some(design));
    assert!(!ds.behind && ds.behind_reasons.is_empty());
    assert_eq!(ds.completion.unwrap().percent, 50.0);
    let i = of(Some(idle));
    assert_eq!((i.counts.total, i.completion, i.behind), (0, None, false));
    assert_eq!(report.last().unwrap().department, None);
    assert_eq!(of(None).counts.total, 1);

    // Paused work is a deliberate hold, not a sign of falling behind.
    fx.svc
        .pause_tasks(
            aai_tasks::PauseScope::Department(design),
            Actor::Owner,
            "hold",
        )
        .await
        .unwrap();
    let report = fx.svc.department_progress(fx.company).await.unwrap();
    let ds = report
        .iter()
        .find(|r| r.department == Some(design))
        .unwrap();
    assert!(!ds.behind);
    assert_eq!(ds.counts.paused, 1);
}

#[tokio::test]
async fn the_project_dashboard_bundles_one_consistent_read() {
    let fx = Fx::new().await;
    let ada = fx.add_employee("Ada").await;
    let bob = fx.add_employee("Bob").await;
    let eng = fx.add_department("Eng").await;
    let project = active_project(&fx, "Site").await;
    let m = fx
        .svc
        .create_milestone(NewMilestone {
            project: Some(project.id),
            ..NewMilestone::new(fx.company, "v1")
        })
        .await
        .unwrap();
    let mk = |title: &str| NewTask {
        project: Some(project.id),
        ..fx.new_task(title)
    };
    let a = fx
        .svc
        .create_task(NewTask {
            milestone: Some(m.id),
            department: Some(eng),
            ..mk("a")
        })
        .await
        .unwrap();
    let b = fx
        .svc
        .create_task(NewTask {
            milestone: Some(m.id),
            ..mk("b")
        })
        .await
        .unwrap();
    let c = fx.svc.create_task(mk("c")).await.unwrap();
    let outside = fx.task("outside").await;
    fx.finish(a.id, ada).await;
    fx.start(b.id, bob).await;
    fx.start(outside.id, ada).await;

    let dash = fx.svc.project_dashboard(project.id).await.unwrap();
    assert_eq!(dash.project.id, project.id);
    assert_eq!(
        (dash.progress.counts.total, dash.progress.counts.completed),
        (3, 1)
    );
    assert_eq!(dash.milestones.len(), 1);
    assert_eq!(
        dash.milestones[0].milestone.status,
        MilestoneStatus::InProgress
    );
    assert_eq!(dash.milestones[0].completion.unwrap().percent, 50.0);
    // Departments and assignees are counted over this project's tasks only.
    assert_eq!(dash.by_department.len(), 2);
    assert_eq!(dash.by_department[0].department, Some(eng));
    assert_eq!(dash.by_department[1].counts.total, 2);
    let load = |e| dash.by_assignee.iter().find(|w| w.employee == e).unwrap();
    assert_eq!((load(ada).completed, load(ada).in_progress), (1, 0));
    assert_eq!(load(bob).in_progress, 1);
    assert_eq!(dash.unassigned_open, 1);
    // Recent changes: newest first, and only this project's tasks.
    let own = [a.id, b.id, c.id];
    assert!(dash.recent_changes.iter().all(|h| own.contains(&h.task)));
    assert!(dash.recent_changes.windows(2).all(|w| w[0].seq > w[1].seq));
    assert_eq!(
        (dash.recent_changes[0].task, dash.recent_changes[0].to),
        (b.id, TaskStatus::InProgress)
    );
    // a: created, ready, assigned, in progress, completed; b: four of those; c: created.
    assert_eq!(dash.recent_changes.len(), 5 + 4 + 1);
}

#[tokio::test]
async fn period_reports_are_counted_from_the_status_history() {
    let fx = Fx::with_manual_clock().await;
    let who = fx.add_employee("Ada").await;
    let begin = fx.time();

    // A: two hours of work, start to finish.
    let a = fx.task("a").await;
    fx.start(a.id, who).await;
    fx.advance(Duration::hours(2));
    let a_done = fx.svc.complete(a.id, passing(0)).await.unwrap().task;

    // B: one hour of work, one hour waiting, one hour of rework after review.
    fx.advance(Duration::days(1));
    let b = fx.task("b").await;
    fx.start(b.id, who).await;
    fx.advance(Duration::minutes(30));
    fx.go(b.id, TaskStatus::Reviewing).await;
    fx.advance(Duration::minutes(30));
    fx.go(b.id, TaskStatus::InProgress).await; // sent back: rework
    fx.go(b.id, TaskStatus::Waiting).await;
    fx.advance(Duration::hours(1));
    fx.go(b.id, TaskStatus::InProgress).await;
    fx.advance(Duration::hours(1));
    let b_done = fx.svc.complete(b.id, passing(0)).await.unwrap().task;
    assert_eq!(b_done.active_micros, 2 * 3600 * 1_000_000);

    // C: fails for a known reason, is retried, fails again without a category.
    let c = fx.task("c").await;
    fx.start(c.id, who).await;
    fx.svc
        .fail(
            c.id,
            FailureInfo {
                category: FailureCategory::Tool,
                message: "linker crashed".into(),
            },
        )
        .await
        .unwrap();
    fx.svc.retry(c.id).await.unwrap();
    fx.go(c.id, TaskStatus::InProgress).await;
    fx.svc
        .transition(
            c.id,
            Transition::to(TaskStatus::Failed).with_reason("still broken"),
        )
        .await
        .unwrap();

    let range = ReportRange::new(begin - Duration::hours(1), fx.time() + Duration::hours(1));
    let report = fx.svc.reports(fx.company, range).await.unwrap();
    assert_eq!(report.completed_total, 2);
    let day_a = a_done.completed_at.unwrap().date_naive();
    let day_b = b_done.completed_at.unwrap().date_naive();
    for day in &report.completed_per_day {
        let expected = usize::from(day.date == day_a) + usize::from(day.date == day_b);
        assert_eq!(day.completed, expected, "{}", day.date);
    }
    let first = range.from.date_naive();
    let last = (range.to - Duration::microseconds(1)).date_naive();
    assert_eq!(
        report.completed_per_day.len() as i64,
        (last - first).num_days() + 1,
        "every day of the range is present"
    );
    assert_eq!(report.failures_total, 2);
    assert_eq!(report.failures_by_category[&FailureCategory::Tool], 1);
    assert_eq!(report.failures_by_category[&FailureCategory::Unknown], 1);
    assert_eq!(report.failures_by_category[&FailureCategory::Model], 0);
    assert_eq!(
        report.failures_by_category.len(),
        FailureCategory::ALL.len()
    );
    // A: 2h start to finish. B: 3h start to finish, of which 2h were work.
    assert_eq!(report.cycle_time_samples, 2);
    assert_eq!(report.average_cycle_seconds, Some(2.5 * 3600.0));
    assert_eq!(report.average_active_seconds, Some(2.0 * 3600.0));
    assert_eq!((report.reopened, report.reopened_tasks), (1, 1));
    assert_eq!((report.rework, report.reworked_tasks), (1, 1));

    // A period before any of it happened is all zeros, and averages nothing.
    let earlier = ReportRange::new(begin - Duration::days(10), begin - Duration::days(5));
    let quiet = fx.svc.reports(fx.company, earlier).await.unwrap();
    assert_eq!(
        (quiet.completed_total, quiet.failures_total, quiet.rework),
        (0, 0, 0)
    );
    assert_eq!(quiet.average_cycle_seconds, None);
    assert!(quiet.completed_per_day.iter().all(|d| d.completed == 0));
    // Only the first day: B and C are outside it.
    let day_one = ReportRange::new(begin, begin + Duration::hours(3));
    let one = fx.svc.reports(fx.company, day_one).await.unwrap();
    assert_eq!((one.completed_total, one.failures_total), (1, 0));
    assert_eq!(one.average_cycle_seconds, Some(7200.0));

    for bad in [
        ReportRange::new(begin, begin),
        ReportRange::new(begin, begin - Duration::days(1)),
        ReportRange::last_days(400, begin),
    ] {
        assert!(matches!(
            fx.svc.reports(fx.company, bad).await.unwrap_err(),
            TaskError::Invalid(_)
        ));
    }
}

// --------------------------------------------------------------- timeline

#[tokio::test]
async fn the_timeline_is_assembled_from_real_records_only() {
    let mut fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let t = fx.task("Build API").await;
    let other = fx.task("Other task").await;
    let log = fx.db.events();
    let pause = || tokio::time::sleep(std::time::Duration::from_millis(3));

    fx.go(t.id, TaskStatus::Ready).await;
    fx.svc.claim(t.id, who).await.unwrap();
    // The application persists what the bus carries.
    for e in fx.drain() {
        log.append(&e).await.unwrap();
    }
    pause().await;

    // Agent runtime events, written by another subsystem straight to the log.
    let run = json!("run-7");
    let runtime = [
        (
            EventKind::AgentStarted,
            "Ada started work",
            json!({"task_id": t.id, "run_id": run, "employee_id": who}),
        ),
        (
            EventKind::AgentModelSwitched,
            "Switched to a larger model",
            json!({"task_id": t.id, "run_id": run, "to_model": "large"}),
        ),
        (
            EventKind::AgentHandover,
            "Handover report saved",
            json!({"task_id": t.id, "run_id": run, "actor": {"kind": "employee", "id": who}}),
        ),
        (
            EventKind::AgentResumed,
            "Resumed from handover",
            json!({"task_id": t.id, "run_id": run}),
        ),
        (
            EventKind::AgentCompleted,
            "Run finished",
            json!({"task_id": t.id, "run_id": run}),
        ),
    ];
    for (kind, summary, payload) in &runtime {
        log.append(&Event::new(*kind, *summary, payload.clone()))
            .await
            .unwrap();
        pause().await;
    }
    // Records that must not show up: another task's run, a payload without a
    // task, and a row whose payload is not even JSON.
    log.append(&Event::new(
        EventKind::AgentStarted,
        "someone else",
        json!({"task_id": other.id}),
    ))
    .await
    .unwrap();
    log.append(&Event::new(
        EventKind::SettingsChanged,
        "unrelated",
        serde_json::Value::Null,
    ))
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO events (id, kind, at, summary, payload)
         VALUES ('corrupt-row', 'agent_started', '2026-01-01T00:00:00.000000Z', 'corrupt', '{not json')",
    )
    .execute(fx.db.pool())
    .await
    .unwrap();

    fx.svc.complete(t.id, passing(0)).await.unwrap();
    for e in fx.drain() {
        log.append(&e).await.unwrap();
    }

    let timeline = fx.svc.task_timeline(t.id, 100).await.unwrap();
    let kinds: Vec<&str> = timeline.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(
        kinds,
        [
            "task_created",
            "status_changed", // backlog -> ready
            "status_changed", // ready -> in_progress (claimed)
            "task_assigned",
            "agent_started",
            "agent_model_switched",
            "agent_handover",
            "agent_resumed",
            "agent_completed",
            "status_changed", // in_progress -> completed
        ],
        "status events from the log are not listed twice"
    );
    assert!(timeline.windows(2).all(|w| w[0].at <= w[1].at));
    assert_eq!(timeline[0].source, TimelineSource::StatusHistory);
    assert_eq!(timeline[0].summary, "Created as backlog");
    assert_eq!(timeline[2].actor, Some(Actor::Employee(who)));
    assert_eq!(timeline[2].payload["cause"], "claimed");
    let started = &timeline[4];
    assert_eq!(started.source, TimelineSource::EventLog);
    assert_eq!(started.summary, "Ada started work");
    assert_eq!(started.payload["run_id"], "run-7");
    assert_eq!(
        started.actor, None,
        "no actor is guessed when none was recorded"
    );
    assert_eq!(timeline[6].actor, Some(Actor::Employee(who)));
    assert_eq!(timeline[9].summary, "in_progress -> completed");

    // The limit keeps the most recent entries, still in chronological order.
    let recent = fx.svc.task_timeline(t.id, 3).await.unwrap();
    let kinds: Vec<&str> = recent.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(
        kinds,
        ["agent_resumed", "agent_completed", "status_changed"]
    );
    assert!(fx.svc.task_timeline(t.id, 0).await.unwrap().is_empty());

    // A task with no run shows its own history and nothing invented.
    let quiet = fx.svc.task_timeline(other.id, 100).await.unwrap();
    let kinds: Vec<&str> = quiet.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(kinds, ["task_created", "agent_started"]);
    assert!(matches!(
        fx.svc.task_timeline(TaskId::new(), 10).await.unwrap_err(),
        TaskError::NotFound { .. }
    ));
}

#[tokio::test]
async fn the_timeline_names_employees_instead_of_ids() {
    let mut fx = Fx::new().await;
    let ada = fx.add_employee("Ada").await;
    let t = fx.task("Build API").await;
    let log = fx.db.events();

    fx.svc.assign(t.id, ada).await.unwrap();
    for e in fx.drain() {
        log.append(&e).await.unwrap();
    }
    // A record written before summaries carried names, and one naming an
    // employee who no longer exists.
    let gone = EmployeeId::new();
    for summary in [
        format!("Task \"Build API\" assigned to employee {ada}"),
        format!("Task \"Build API\" unassigned from employee {gone}"),
    ] {
        tokio::time::sleep(std::time::Duration::from_millis(3)).await;
        log.append(&Event::new(
            EventKind::TaskAssigned,
            summary,
            json!({"task_id": t.id, "assignee_id": ada}),
        ))
        .await
        .unwrap();
    }

    let timeline = fx.svc.task_timeline(t.id, 100).await.unwrap();
    let assigned: Vec<&str> = timeline
        .iter()
        .filter(|e| e.kind == "task_assigned")
        .map(|e| e.summary.as_str())
        .collect();
    let unknown = format!("Task \"Build API\" unassigned from employee {gone}");
    assert_eq!(
        assigned,
        [
            "Task \"Build API\" assigned to Ada",
            "Task \"Build API\" assigned to Ada",
            unknown.as_str(),
        ]
    );
    let first = timeline.iter().find(|e| e.kind == "task_assigned").unwrap();
    assert_eq!(
        first.payload["assignee_id"],
        json!(ada),
        "the record keeps the id"
    );
}
