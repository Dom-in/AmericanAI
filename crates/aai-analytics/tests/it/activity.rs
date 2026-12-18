//! Event activity, incidents, recovery times and handover outcomes.

use crate::seed::{TaskSeed, World, at, march, range};
use aai_analytics::activity::IncidentKind;
use aai_analytics::{Bucket, Filter, Page, TimeRange, UtcOffset};
use serde_json::json;

#[tokio::test]
async fn event_counts_by_kind_over_time() {
    let w = World::new().await;
    let ada = w.employee("Ada", None).await;
    let tagged = json!({"company_id": w.company, "employee_id": ada});
    w.event("task_created", "2026-03-02T10:00:00Z", tagged.clone())
        .await;
    w.event("task_created", "2026-03-02T23:30:00Z", tagged.clone())
        .await;
    w.event(
        "task_status_changed",
        "2026-03-03T10:00:00Z",
        tagged.clone(),
    )
    .await;
    w.event(
        "model_request_completed",
        "2026-03-03T11:00:00Z",
        json!({"account_id": "a"}),
    )
    .await;
    w.event(
        "emergency_stop",
        "2026-03-04T11:00:00Z",
        serde_json::Value::Null,
    )
    .await;
    w.event("task_created", "2026-04-02T10:00:00Z", tagged)
        .await;

    let r = range("2026-03-02T00:00:00Z", "2026-03-05T00:00:00Z");
    let a = w
        .svc
        .activity_series(&Filter::default(), &r, Bucket::Day)
        .await
        .unwrap();
    assert_eq!(a.total.value, Some(5));
    assert_eq!(a.totals_by_kind.get("task_created"), Some(&2));
    let per_day: Vec<(&str, u64)> = a
        .points
        .iter()
        .map(|p| (p.bucket.key.as_str(), p.total))
        .collect();
    assert_eq!(
        per_day,
        [("2026-03-02", 2), ("2026-03-03", 2), ("2026-03-04", 1)]
    );
    assert_eq!(a.points[1].by_kind.get("model_request_completed"), Some(&1));

    // At +01:00 the 23:30 event belongs to the next day.
    let plus1 = UtcOffset::from_minutes(60).unwrap();
    let r1 = TimeRange::new(
        at("2026-03-01T23:00:00Z"),
        at("2026-03-04T23:00:00Z"),
        plus1,
    )
    .unwrap();
    let a1 = w
        .svc
        .activity_series(&Filter::default(), &r1, Bucket::Day)
        .await
        .unwrap();
    let per_day: Vec<(&str, u64)> = a1
        .points
        .iter()
        .map(|p| (p.bucket.key.as_str(), p.total))
        .collect();
    assert_eq!(
        per_day,
        [("2026-03-02", 1), ("2026-03-03", 3), ("2026-03-04", 1)]
    );

    // A company filter keeps only events that carry the company id.
    let scoped = w
        .svc
        .activity_series(&Filter::company(w.company), &r, Bucket::Day)
        .await
        .unwrap();
    assert_eq!(scoped.total.value, Some(3));
    assert!(!scoped.totals_by_kind.contains_key("emergency_stop"));
    assert_eq!(scoped.points.len(), 3, "empty buckets stay in the series");
}

#[tokio::test]
async fn incident_list_merges_every_recorded_source() {
    let w = World::new().await;
    let ada = w.employee("Ada", None).await;
    let acc = w.account("Main", "anthropic", None).await;
    let other = aai_core::id::CompanyId::new();
    w.company_row(other, "Other", None).await;

    let run = w
        .run(
            ada,
            None,
            "failed",
            "2026-03-05T08:00:00Z",
            Some("2026-03-05T09:00:00Z"),
            3,
        )
        .await;
    w.event(
        "agent_failed",
        "2026-03-05T09:00:00Z",
        json!({"run_id": run, "employee_id": ada, "company_id": w.company, "reason": "out of budget"}),
    )
    .await;
    w.event(
        "agent_failed",
        "2026-03-05T09:30:00Z",
        json!({"company_id": other, "reason": "elsewhere"}),
    )
    .await;
    w.event(
        "emergency_stop",
        "2026-03-06T09:00:00Z",
        serde_json::Value::Null,
    )
    .await;
    w.event(
        "emergency_resume",
        "2026-03-06T09:05:00Z",
        serde_json::Value::Null,
    )
    .await;
    w.event(
        "agent_recovered",
        "2026-03-07T09:00:00Z",
        json!({"run_id": run, "employee_id": ada, "company_id": w.company, "uncertain_operations": 2}),
    )
    .await;
    w.tool_execution(run, "uncertain", "2026-03-07T08:59:00Z")
        .await;
    w.tool_execution(run, "succeeded", "2026-03-07T08:58:00Z")
        .await;
    let task = w
        .task(TaskSeed::new("Deploy", "failed").assignee(ada))
        .await;
    w.history(task, Some("in_progress"), "failed", "2026-03-08T09:00:00Z")
        .await;
    w.health_event(acc, "2026-03-09T09:00:00Z", "unavailable", None)
        .await;
    w.health_event(acc, "2026-03-09T10:00:00Z", "healthy", None)
        .await;
    w.event(
        "workflow_failed",
        "2026-03-10T09:00:00Z",
        json!({"company_id": w.company, "error": "step 2 failed"}),
    )
    .await;

    let list = w
        .svc
        .incidents(&Filter::company(w.company), &march(), Page::default())
        .await
        .unwrap();
    let kinds: Vec<IncidentKind> = list.page.items.iter().map(|i| i.kind).collect();
    assert_eq!(
        kinds,
        [
            IncidentKind::WorkflowFailed,
            IncidentKind::AccountUnavailable,
            IncidentKind::TaskFailed,
            IncidentKind::CrashRecovery,
            IncidentKind::UncertainToolExecution,
            IncidentKind::EmergencyStop,
            IncidentKind::AgentFailed,
        ],
        "newest first; the other company's failure is not listed, global incidents are"
    );
    assert_eq!(list.page.total, 7);
    assert_eq!(list.by_kind.get(&IncidentKind::AgentFailed), Some(&1));
    let by = |k: IncidentKind| list.page.items.iter().find(|i| i.kind == k).unwrap();
    assert_eq!(
        by(IncidentKind::AgentFailed).detail.as_deref(),
        Some("out of budget")
    );
    assert_eq!(by(IncidentKind::AgentFailed).run_id, Some(run.to_string()));
    assert_eq!(
        by(IncidentKind::CrashRecovery).detail.as_deref(),
        Some("2 operation(s) with unknown outcome")
    );
    assert_eq!(
        by(IncidentKind::TaskFailed).summary,
        "Task \"Deploy\" failed"
    );
    assert_eq!(by(IncidentKind::TaskFailed).detail.as_deref(), Some("tool"));
    assert_eq!(
        by(IncidentKind::AccountUnavailable).account_id,
        Some(acc.to_string())
    );
    assert_eq!(
        by(IncidentKind::UncertainToolExecution).employee_id,
        Some(ada.to_string())
    );
    assert_eq!(
        by(IncidentKind::WorkflowFailed).detail.as_deref(),
        Some("step 2 failed")
    );

    let everything = w
        .svc
        .incidents(&Filter::default(), &march(), Page::new(2, 1))
        .await
        .unwrap();
    assert_eq!(everything.page.total, 8);
    assert_eq!(everything.page.items.len(), 2);
    assert_eq!(
        everything.page.items[0].kind,
        IncidentKind::AccountUnavailable
    );

    let o = w.svc.overview(w.company, &march()).await.unwrap();
    assert_eq!(
        o.incidents.value.as_ref().map(|m| m.values().sum::<u64>()),
        Some(7)
    );
}

#[tokio::test]
async fn mean_time_to_recovery_after_provider_failures() {
    let w = World::new().await;
    let a = w.account("A", "anthropic", None).await;
    let b = w.account("B", "openai", None).await;
    // A: down 1h, then down 3h (degraded then unavailable), then an open episode.
    w.health_event(a, "2026-03-02T10:00:00Z", "degraded", None)
        .await;
    w.health_event(a, "2026-03-02T11:00:00Z", "healthy", None)
        .await;
    w.health_event(a, "2026-03-05T10:00:00Z", "degraded", None)
        .await;
    w.health_event(a, "2026-03-05T11:00:00Z", "unavailable", None)
        .await;
    w.health_event(a, "2026-03-05T13:00:00Z", "healthy", None)
        .await;
    w.health_event(a, "2026-03-19T10:00:00Z", "unavailable", None)
        .await;
    // B: down 2h; began before the range of the second query.
    w.health_event(b, "2026-03-03T10:00:00Z", "unavailable", None)
        .await;
    w.health_event(b, "2026-03-03T12:00:00Z", "healthy", None)
        .await;

    let r = w.svc.recovery(&Filter::default(), &march()).await.unwrap();
    assert_eq!(r.episodes.value, Some(4));
    assert_eq!(r.unrecovered.value, Some(1));
    let d = r.time_to_recovery_seconds.value.as_ref().unwrap();
    assert_eq!(d.count, 3);
    assert_eq!(d.mean, 2.0 * 3600.0, "mean of 1h, 2h and 3h");
    assert_eq!((d.min, d.p50, d.max), (3600.0, 7200.0, 10_800.0));
    assert_eq!(
        (
            r.time_to_recovery_seconds.coverage.known,
            r.time_to_recovery_seconds.coverage.total
        ),
        (3, 4)
    );
    assert_eq!(r.list[0].recovered_at, None);
    assert_eq!(r.list[1].worst_status, "unavailable");

    let only_a = w
        .svc
        .recovery(
            &Filter {
                account: Some(a),
                ..Filter::default()
            },
            &march(),
        )
        .await
        .unwrap();
    assert_eq!(only_a.episodes.value, Some(3));
    let week = range("2026-03-04T00:00:00Z", "2026-03-06T00:00:00Z");
    let r = w.svc.recovery(&Filter::default(), &week).await.unwrap();
    assert_eq!(r.episodes.value, Some(1));
    assert_eq!(
        r.time_to_recovery_seconds.value.as_ref().map(|d| d.mean),
        Some(10_800.0)
    );

    // Only an open episode in the range: the time to recovery is unknown.
    let late = range("2026-03-19T00:00:00Z", "2026-03-21T00:00:00Z");
    let r = w.svc.recovery(&Filter::default(), &late).await.unwrap();
    assert_eq!(r.episodes.value, Some(1));
    assert_eq!(r.time_to_recovery_seconds.value, None);
    assert!(
        r.time_to_recovery_seconds
            .unknown_reason()
            .is_some_and(|x| x.contains("recorded recovery"))
    );
}

#[tokio::test]
async fn handover_success_means_the_run_continued_to_completion() {
    let w = World::new().await;
    let ada = w.employee("Ada", None).await;
    let done = w
        .run(
            ada,
            None,
            "completed",
            "2026-03-05T08:00:00Z",
            Some("2026-03-05T12:00:00Z"),
            9,
        )
        .await;
    w.handover(done, ada, "usage_limit", "2026-03-05T09:00:00Z")
        .await;
    w.handover(done, ada, "provider_unavailable", "2026-03-05T10:00:00Z")
        .await;
    let failed = w
        .run(
            ada,
            None,
            "failed",
            "2026-03-06T08:00:00Z",
            Some("2026-03-06T12:00:00Z"),
            9,
        )
        .await;
    w.handover(failed, ada, "usage_limit", "2026-03-06T09:00:00Z")
        .await;
    let open = w
        .run(
            ada,
            None,
            "waiting_for_resources",
            "2026-03-07T08:00:00Z",
            None,
            2,
        )
        .await;
    w.handover(open, ada, "usage_limit", "2026-03-07T09:00:00Z")
        .await;

    let h = w
        .svc
        .handover_outcomes(&Filter::company(w.company), &march())
        .await
        .unwrap();
    let c = h.counts.value.as_ref().unwrap();
    assert_eq!(c.total, 4);
    assert_eq!(
        (
            c.continued_to_completion,
            c.run_failed,
            c.handed_over_again,
            c.still_open
        ),
        (1, 1, 1, 1)
    );
    assert_eq!(h.success_rate.value, Some(0.5));
    assert_eq!(
        (h.success_rate.coverage.known, h.success_rate.coverage.total),
        (2, 4)
    );
    let usage_limit = &h.by_reason["usage_limit"];
    assert_eq!(
        (
            usage_limit.total,
            usage_limit.handed_over_again,
            usage_limit.run_failed
        ),
        (3, 1, 1)
    );
    assert_eq!(
        h.by_reason["provider_unavailable"].continued_to_completion,
        1
    );

    // Only undecided handovers: the rate is unknown, not 0%.
    let r = range("2026-03-07T00:00:00Z", "2026-03-08T00:00:00Z");
    let h = w
        .svc
        .handover_outcomes(&Filter::default(), &r)
        .await
        .unwrap();
    assert_eq!(h.success_rate.value, None);
    assert_eq!(h.counts.value.as_ref().map(|c| c.still_open), Some(1));
}
