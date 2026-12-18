//! Reporting.

use super::*;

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
