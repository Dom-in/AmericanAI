//! With nothing recorded, every derived figure is unknown: no zero pretends
//! to be a measurement and nothing divides by zero.

use crate::seed::{World, march};
use aai_analytics::resources::usage::UsageGroup;
use aai_analytics::workforce::WorkforceGroup;
use aai_analytics::{
    Bucket, BuiltinReport, Filter, Page, Range, RangePreset, UtcOffset, to_csv, to_json,
    to_markdown,
};

#[tokio::test]
async fn usage_queries_on_an_empty_database() {
    let w = World::new().await;
    let f = Filter::default();
    let r = march();

    let totals = w.svc.usage_totals(&f, &r).await.unwrap();
    assert_eq!(
        totals.requests.value,
        Some(0),
        "a count of zero rows is a real count"
    );
    assert_eq!(totals.cost_usd.value, None);
    assert!(totals.cost_usd.unknown_reason().is_some());
    assert!(!totals.cost_usd.lower_bound);
    assert_eq!(totals.input_tokens.value, None);
    assert_eq!(totals.output_tokens.value, None);
    assert_eq!(totals.error_rate.value, None, "0/0 is unknown, not 0%");

    assert!(
        w.svc
            .usage_breakdown(&f, &r, UsageGroup::Model, Page::default())
            .await
            .unwrap()
            .items
            .is_empty()
    );
    let series = w.svc.usage_series(&f, &r, Bucket::Day).await.unwrap();
    assert_eq!(series.len(), 31, "every day of the range is present");
    assert!(series.iter().all(|p| p.figures.cost_usd.value.is_none()));

    let errors = w.svc.error_breakdown(&f, &r).await.unwrap();
    assert_eq!(errors.error_rate.value, None);
    assert!(errors.by_kind.is_empty() && errors.by_class.is_empty());
    assert_eq!(w.svc.latency(&f, &r).await.unwrap().value, None);

    let switches = w.svc.switches(&f, &r).await.unwrap();
    assert_eq!(switches.fallbacks.value, Some(0));
    assert!(switches.recent.is_empty());
    assert!(w.svc.account_resources(&f, &r).await.unwrap().is_empty());
    assert!(w.svc.model_quality(&f).await.unwrap().is_empty());

    // An open-ended range over no data yields no buckets at all.
    let all = w
        .svc
        .resolve(Range::from(RangePreset::AllTime), UtcOffset::UTC)
        .unwrap();
    assert!(
        w.svc
            .usage_series(&f, &all, Bucket::Month)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn overview_of_a_company_with_nothing_in_it() {
    let w = World::new().await;
    let o = w.svc.overview(w.company, &march()).await.unwrap();
    assert_eq!(o.company_name, "Acme");
    assert_eq!(
        o.completion.value, None,
        "no tasks: no completion percentage"
    );
    assert!(
        o.completion
            .unknown_reason()
            .is_some_and(|r| r.contains("no tasks"))
    );
    assert_eq!(o.tasks.value.as_ref().map(|c| c.total), Some(0));
    assert_eq!(o.usage.cost_usd.value, None);
    assert_eq!(o.budget.limit_usd.value, None);
    assert_eq!(o.budget.spend_usd.value, None);
    assert_eq!(o.budget.fraction_used.value, None);
    assert_eq!(o.budget.exceeded.value, None);
    assert_eq!(o.budget.projection.value, None);
    assert!(o.budget.projection.withheld.is_some());
    assert_eq!(o.open_runs.value.as_ref().map(|r| r.total), Some(0));
    assert_eq!(o.pending_approvals.value, Some(0));
    assert!(o.incidents.value.as_ref().is_some_and(|m| m.is_empty()));

    let missing = w
        .svc
        .overview(aai_core::id::CompanyId::new(), &march())
        .await;
    assert!(matches!(
        missing,
        Err(aai_analytics::AnalyticsError::NotFound { .. })
    ));
}

#[tokio::test]
async fn workforce_projects_and_reliability_on_an_empty_company() {
    let w = World::new().await;
    let f = Filter::company(w.company);
    let r = march();

    let rows = w
        .svc
        .workforce(&f, &r, WorkforceGroup::Company, Page::default())
        .await
        .unwrap();
    assert_eq!(rows.items.len(), 1);
    let row = &rows.items[0];
    assert_eq!(row.employees, 0);
    assert_eq!(row.tasks.completed.value, Some(0));
    assert_eq!(row.tasks.cycle_time_seconds.value, None);
    assert_eq!(row.tasks.lead_time_seconds.value, None);
    assert_eq!(row.review.first_time_acceptance_rate.value, None);
    assert_eq!(row.blockers.blocked_task_seconds.value, None);
    assert_eq!(row.agent_status_seconds.value, None);
    assert_eq!(row.cost_per_completed_task.value, None);
    assert!(
        w.svc
            .workforce(&f, &r, WorkforceGroup::Employee, Page::default())
            .await
            .unwrap()
            .items
            .is_empty()
    );

    assert!(
        w.svc
            .project_summaries(w.company, Page::default(), UtcOffset::UTC)
            .await
            .unwrap()
            .items
            .is_empty()
    );
    let project = w.project("Empty", "planning", "2026-03-01T00:00:00Z").await;
    let p = w.svc.project_report(project, UtcOffset::UTC).await.unwrap();
    assert_eq!(p.completion.value, None);
    assert_eq!(p.usage_to_date.cost_usd.value, None);
    assert_eq!(p.forecast.value, None);
    assert!(
        p.forecast
            .withheld
            .as_deref()
            .is_some_and(|r| r.contains("no tasks"))
    );
    assert_eq!(
        p.risk.status,
        aai_analytics::projects::risk::RiskStatus::NoData
    );
    let burn = w.svc.burn_chart(project, &r, Bucket::Week).await.unwrap();
    assert!(
        burn.points
            .iter()
            .all(|pt| pt.scope == 0 && pt.completed == 0)
    );

    let rec = w.svc.recovery(&f, &r).await.unwrap();
    assert_eq!(rec.episodes.value, Some(0));
    assert_eq!(rec.time_to_recovery_seconds.value, None);
    let hand = w.svc.handover_outcomes(&f, &r).await.unwrap();
    assert_eq!(hand.success_rate.value, None);
    let activity = w.svc.activity_series(&f, &r, Bucket::Day).await.unwrap();
    assert_eq!(activity.total.value, Some(0));
    assert_eq!(activity.points.len(), 31);
    assert_eq!(
        w.svc
            .incidents(&f, &r, Page::default())
            .await
            .unwrap()
            .page
            .total,
        0
    );
}

#[tokio::test]
async fn every_builtin_report_renders_on_an_empty_company() {
    let w = World::new().await;
    let project = w.project("Empty", "planning", "2026-03-01T00:00:00Z").await;
    for b in BuiltinReport::ALL {
        let def = b
            .definition(w.company, Some(project), UtcOffset::UTC)
            .unwrap();
        let report = w.svc.build_report(&def).await.unwrap();
        let md = to_markdown(&report);
        assert!(md.starts_with(&format!("# {}", b.name())));
        assert!(
            !md.contains("NaN") && !md.contains("inf"),
            "{}: {md}",
            b.name()
        );
        assert!(!to_json(&report).unwrap().contains("NaN"));
        for file in to_csv(&report) {
            assert!(
                file.content.ends_with("\r\n"),
                "{} has a header row",
                file.name
            );
        }
    }
}
