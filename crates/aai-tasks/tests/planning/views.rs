//! Filters, sorts and saved views.

use super::*;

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
            category: Some(TaskCategory::Bug),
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
                category: Some(if title.contains("bug") {
                    TaskCategory::Bug
                } else {
                    TaskCategory::Other
                }),
                ..fx.new_task(title)
            })
            .await
            .unwrap();
    }
    let other = fx.add_company("Other").await;
    fx.svc
        .create_task(NewTask {
            category: Some(TaskCategory::Bug),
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
