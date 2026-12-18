//! Burn charts and forecasts.

use super::*;

#[tokio::test]
async fn burn_chart_uses_recorded_times_and_stops_at_now() {
    let w = World::new().await;
    let p = w.project("Apollo", "active", "2026-03-01T00:00:00Z").await;
    w.task(
        TaskSeed::new("A", "completed")
            .project(p)
            .created("2026-03-02T10:00:00Z")
            .completed("2026-03-04T10:00:00Z"),
    )
    .await;
    w.task(
        TaskSeed::new("B", "completed")
            .project(p)
            .created("2026-03-02T11:00:00Z")
            .completed("2026-03-18T10:00:00Z"),
    )
    .await;
    w.task(
        TaskSeed::new("C", "in_progress")
            .project(p)
            .created("2026-03-10T10:00:00Z"),
    )
    .await;
    let cancelled = w
        .task(
            TaskSeed::new("D", "cancelled")
                .project(p)
                .created("2026-03-03T10:00:00Z"),
        )
        .await;
    w.history(cancelled, None, "ready", "2026-03-03T10:00:00Z")
        .await;
    w.history(
        cancelled,
        Some("ready"),
        "cancelled",
        "2026-03-11T10:00:00Z",
    )
    .await;
    // Cancelled with no record of when: left out and reported.
    w.task(
        TaskSeed::new("E", "cancelled")
            .project(p)
            .created("2026-03-03T10:00:00Z"),
    )
    .await;

    let r = range("2026-03-02T00:00:00Z", "2026-03-30T00:00:00Z");
    let burn = w.svc.burn_chart(p, &r, Bucket::Week).await.unwrap();
    assert_eq!(burn.cancelled_without_time, 1);
    assert_eq!(burn.basis.value, Some(4));
    assert_eq!(
        (burn.basis.coverage.known, burn.basis.coverage.total),
        (4, 5)
    );
    let got: Vec<(&str, u64, u64, u64, bool)> = burn
        .points
        .iter()
        .map(|pt| {
            (
                pt.bucket.key.as_str(),
                pt.scope,
                pt.completed,
                pt.remaining,
                pt.partial,
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            ("2026-03-02", 3, 1, 2, false), // A, B, D created; A done
            ("2026-03-09", 3, 1, 2, false), // C created, D cancelled
            ("2026-03-16", 3, 2, 1, true),  // B done; the week is still running
        ],
        "the week starting 2026-03-23 is in the future and is not invented"
    );

    let daily = w
        .svc
        .burn_chart(
            p,
            &range("2026-03-10T00:00:00Z", "2026-03-13T00:00:00Z"),
            Bucket::Day,
        )
        .await
        .unwrap();
    let got: Vec<(u64, u64)> = daily
        .points
        .iter()
        .map(|pt| (pt.scope, pt.completed))
        .collect();
    assert_eq!(got, [(4, 1), (3, 1), (3, 1)]);
}

#[tokio::test]
async fn forecast_needs_history_and_is_labelled_as_a_projection() {
    let w = World::new().await;
    let p = w.project("Apollo", "active", "2026-01-05T00:00:00Z").await;
    for i in 0..6 {
        w.task(TaskSeed::new(&format!("Open {i}"), "ready").project(p))
            .await;
    }
    // Two completions, in one week: under both thresholds.
    for d in ["2026-03-10", "2026-03-11"] {
        w.task(
            TaskSeed::new("Done", "completed")
                .project(p)
                .completed(&format!("{d}T10:00:00Z")),
        )
        .await;
    }
    let r = w.svc.project_report(p, UtcOffset::UTC).await.unwrap();
    assert_eq!(r.forecast.value, None);
    assert!(
        r.forecast
            .withheld
            .as_deref()
            .is_some_and(|x| x.contains("5 completed tasks")),
        "{:?}",
        r.forecast.withheld
    );
    assert!(r.forecast.is_projection);

    // Throughput: 2 per week over the four complete weeks before this one.
    for d in [
        "2026-02-17",
        "2026-02-18",
        "2026-02-24",
        "2026-02-25",
        "2026-03-03",
        "2026-03-04",
    ] {
        w.task(
            TaskSeed::new("Done", "completed")
                .project(p)
                .completed(&format!("{d}T10:00:00Z")),
        )
        .await;
    }
    let r = w.svc.project_report(p, UtcOffset::UTC).await.unwrap();
    let recent: Vec<(&str, u64, bool)> = r
        .throughput
        .iter()
        .rev()
        .take(5)
        .map(|t| (t.week.key.as_str(), t.completed, t.partial))
        .collect();
    assert_eq!(
        recent,
        [
            ("2026-03-16", 0, true),
            ("2026-03-09", 2, false),
            ("2026-03-02", 2, false),
            ("2026-02-23", 2, false),
            ("2026-02-16", 2, false),
        ]
    );
    // Ten complete weeks since the project began (Jan 5): 8 completions, 6 tasks remain.
    let f = &r.forecast;
    assert_eq!(f.samples, 10);
    assert!(f.withheld.is_none());
    assert_eq!(f.value, Some(6.0 / 0.8));
    assert_eq!(f.low, Some(3.0), "at the 75th percentile week (2 per week)");
    assert_eq!(
        f.high, None,
        "the 25th percentile week completed nothing: no upper bound"
    );
    assert!(f.method.contains("assumes the scope"));

    // A finished project has nothing to forecast.
    let done = w.project("Done", "completed", "2026-01-05T00:00:00Z").await;
    w.task(
        TaskSeed::new("Only", "completed")
            .project(done)
            .completed("2026-03-10T10:00:00Z"),
    )
    .await;
    let r = w.svc.project_report(done, UtcOffset::UTC).await.unwrap();
    assert_eq!(r.forecast.value, None);
    assert!(
        r.forecast
            .withheld
            .as_deref()
            .is_some_and(|x| x.contains("no task is unfinished"))
    );

    // "As of" an earlier date the same data gives the earlier answer.
    let earlier = AnalyticsService::as_of(w.db.clone(), at("2026-02-01T00:00:00Z"));
    let r = earlier.project_report(p, UtcOffset::UTC).await.unwrap();
    assert_eq!(r.forecast.value, None);
}
