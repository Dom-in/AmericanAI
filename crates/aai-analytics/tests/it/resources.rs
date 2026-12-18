//! Accounts: health, availability, limits, budgets, projections, switches.

use crate::seed::{UsageSeed, World, at, march, now, range};
use aai_analytics::resources::SwitchKind;
use aai_analytics::resources::spend::BudgetScope;
use aai_analytics::{AnalyticsService, Filter, UtcOffset};
use serde_json::json;

#[tokio::test]
async fn account_resources_combine_health_usage_errors_latency_and_availability() {
    let w = World::new().await;
    let acc = w.account("Main", "anthropic", Some(50.0)).await;
    let idle = w.account("Idle", "openai", None).await;
    w.set_health(
        acc,
        json!({"status": "degraded", "last_error_kind": "rate_limited", "consecutive_failures": 3,
               "last_error_at": "2026-03-20T11:00:00.000000Z", "unavailable_until": "2026-03-20T13:00:00.000000Z"}),
    )
    .await;
    w.usage(UsageSeed::ok(acc, "2026-03-10T10:00:00Z", 2.0).latency(400))
        .await;
    w.usage(UsageSeed::ok(acc, "2026-03-10T11:00:00Z", 3.0).latency(800))
        .await;
    w.usage(UsageSeed::failed(
        acc,
        "2026-03-10T12:00:00Z",
        "rate_limited",
    ))
    .await;
    w.usage(UsageSeed::failed(
        acc,
        "2026-03-11T12:00:00Z",
        "quota_exhausted",
    ))
    .await;
    w.health_event(acc, "2026-03-05T00:00:00Z", "healthy", None)
        .await;
    w.health_event(
        acc,
        "2026-03-10T12:00:00Z",
        "degraded",
        Some("2026-03-10T12:30:00Z"),
    )
    .await;
    w.health_event(acc, "2026-03-10T14:00:00Z", "healthy", None)
        .await;
    w.health_event(acc, "2026-03-11T12:00:00Z", "unavailable", None)
        .await;
    w.health_event(acc, "2026-03-11T18:00:00Z", "healthy", None)
        .await;

    let list = w
        .svc
        .account_resources(&Filter::default(), &march())
        .await
        .unwrap();
    assert_eq!(list.len(), 2);
    let a = list
        .iter()
        .find(|a| a.account_id == acc.to_string())
        .unwrap();
    assert_eq!(a.health.status, "degraded");
    assert!(
        !a.health.usable_now,
        "inside a cooldown until 13:00, now is 12:00"
    );
    assert_eq!(a.health.consecutive_failures, 3);
    assert_eq!(a.usage.requests.value, Some(4));
    assert_eq!(a.usage.cost_usd.value, Some(5.0));
    assert_eq!(a.errors.failed.value, Some(2));
    assert_eq!(
        a.latency_ms.value.as_ref().map(|d| (d.p50, d.max)),
        Some((400.0, 800.0))
    );

    // Unavailable: the 30-minute cooldown plus six hours of status "unavailable".
    assert_eq!(a.availability.unavailable_seconds.value, Some(6.5 * 3600.0));
    // Degraded outside the cooldown: 12:30 -> 14:00.
    assert_eq!(a.availability.degraded_seconds.value, Some(1.5 * 3600.0));
    assert_eq!(a.availability.cooldowns.value, Some(1));
    assert_eq!(a.availability.changes.len(), 5);
    // The state before the first recorded change (March 1-5) is not assumed.
    assert!(a.availability.unavailable_seconds.lower_bound);
    let cov = &a.availability.unavailable_seconds.coverage;
    assert_eq!(
        cov.total,
        19 * 86_400 + 12 * 3600,
        "the range is observed only up to now"
    );
    assert_eq!(cov.known, cov.total - 4 * 86_400);

    // Limits: only what provider responses left behind is reported.
    assert_eq!(a.limits.requests_remaining.value, None);
    assert_eq!(a.limits.tokens_remaining.value, None);
    assert_eq!(a.limits.quota_remaining_usd.value, None);
    assert!(
        a.limits
            .requests_remaining
            .unknown_reason()
            .is_some_and(|r| r.contains("not recorded"))
    );
    assert_eq!(a.limits.rate_limited_requests.value, Some(1));
    assert_eq!(a.limits.quota_exhausted_requests.value, Some(1));
    assert_eq!(
        a.limits.last_quota_exhausted_at,
        Some(at("2026-03-11T12:00:00Z"))
    );
    assert_eq!(a.limits.cooldown_until, Some(at("2026-03-20T13:00:00Z")));
    assert!(!a.limits.recording_gaps.is_empty());

    let i = list
        .iter()
        .find(|a| a.account_id == idle.to_string())
        .unwrap();
    assert_eq!(i.usage.requests.value, Some(0));
    assert_eq!(i.usage.cost_usd.value, None);
    assert_eq!(i.latency_ms.value, None);
    assert_eq!(
        i.availability.unavailable_seconds.value, None,
        "no health record: unknown, not zero downtime"
    );
    assert!(i.health.usable_now);

    let only = w
        .svc
        .account_resources(
            &Filter {
                provider: Some("openai".into()),
                ..Filter::default()
            },
            &march(),
        )
        .await
        .unwrap();
    assert_eq!(only.len(), 1);
    let avail = w
        .svc
        .account_availability(acc, &range("2026-03-11T00:00:00Z", "2026-03-12T00:00:00Z"))
        .await
        .unwrap();
    assert_eq!(avail.unavailable_seconds.value, Some(6.0 * 3600.0));
    assert!(avail.unavailable_seconds.coverage.is_complete());
}

#[tokio::test]
async fn projection_is_withheld_below_the_threshold_and_labelled_above_it() {
    let w = World::new().await;
    let acc = w.account("Main", "anthropic", Some(100.0)).await;

    // Early in the month: two complete days of data, plenty of requests.
    let early = AnalyticsService::as_of(w.db.clone(), at("2026-03-03T06:00:00Z"));
    for day in 1..=2 {
        for h in 0..15 {
            w.usage(UsageSeed::ok(
                acc,
                &format!("2026-03-0{day}T{h:02}:00:00Z"),
                0.25,
            ))
            .await;
        }
    }
    let list = early
        .account_resources(&Filter::default(), &march())
        .await
        .unwrap();
    let b = &list[0].budget;
    assert_eq!(
        b.scope,
        BudgetScope::Account {
            id: acc.to_string()
        }
    );
    assert_eq!(b.spend_usd.value, Some(7.5));
    assert_eq!(b.limit_usd.value, Some(100.0));
    assert_eq!(
        b.projection.value, None,
        "two complete days is under the threshold of three"
    );
    let why = b.projection.withheld.clone().unwrap();
    assert!(
        why.contains("at least 3 complete days") && why.contains("2 complete day(s)"),
        "{why}"
    );

    // Enough days but too few costed requests on another account.
    let sparse = w.account("Sparse", "openai", Some(10.0)).await;
    for day in 1..=9 {
        w.usage(UsageSeed::ok(
            sparse,
            &format!("2026-03-0{day}T10:00:00Z"),
            0.5,
        ))
        .await;
    }
    let later = AnalyticsService::as_of(w.db.clone(), at("2026-03-11T00:00:00Z"));
    let list = later
        .account_resources(
            &Filter {
                account: Some(sparse),
                ..Filter::default()
            },
            &march(),
        )
        .await
        .unwrap();
    assert_eq!(list[0].budget.projection.value, None);
    assert!(
        list[0]
            .budget
            .projection
            .withheld
            .as_deref()
            .is_some_and(|r| r.contains("9 such request"))
    );

    // Ten complete days: 3.75 on each of the first two, nothing after.
    let list = later
        .account_resources(
            &Filter {
                account: Some(acc),
                ..Filter::default()
            },
            &march(),
        )
        .await
        .unwrap();
    let p = &list[0].budget.projection;
    assert!(p.is_projection);
    assert!(p.withheld.is_none());
    assert_eq!(p.samples, 10);
    // mean day = 7.5 / 10, 21 days remain.
    let expected = 7.5 + 0.75 * 21.0;
    assert!((p.value.unwrap() - expected).abs() < 1e-9, "{:?}", p.value);
    assert_eq!(p.low, Some(7.5), "the 25th percentile day spent nothing");
    assert!(p.method.contains("linear run-rate"));
    assert!(!p.inputs_are_lower_bound);
    assert_eq!(list[0].budget.exceeded.value, Some(false));
    assert_eq!(list[0].budget.fraction_used.value, Some(0.075));
}

#[tokio::test]
async fn budget_with_unknown_costs_never_claims_to_be_within_the_limit() {
    let w = World::new().await;
    w.set_company_budget(10.0).await;
    let ada = w.employee("Ada", None).await;
    let acc = w.account("Main", "anthropic", None).await;
    w.usage(UsageSeed::ok(acc, "2026-03-02T10:00:00Z", 4.0).employee(ada))
        .await;
    w.usage(UsageSeed::unpriced(acc, "2026-03-03T10:00:00Z").employee(ada))
        .await;
    w.usage(UsageSeed::ok(acc, "2026-03-03T10:00:00Z", 50.0))
        .await; // not attributable to the company

    let b = w
        .svc
        .company_budget(w.company, UtcOffset::UTC)
        .await
        .unwrap();
    assert_eq!(b.limit_usd.value, Some(10.0));
    assert_eq!(b.spend_usd.value, Some(4.0));
    assert!(b.spend_usd.lower_bound);
    assert!(b.fraction_used.lower_bound);
    assert_eq!(
        b.exceeded.value, None,
        "below the limit with unknown costs is not 'within budget'"
    );
    assert!(b.remaining_is_upper_bound);
    assert_eq!(b.remaining_usd.value, Some(6.0));

    w.usage(UsageSeed::ok(acc, "2026-03-04T10:00:00Z", 7.0).employee(ada))
        .await;
    let b = w
        .svc
        .company_budget(w.company, UtcOffset::UTC)
        .await
        .unwrap();
    assert_eq!(
        b.exceeded.value,
        Some(true),
        "the known subtotal alone reaches the limit"
    );
    assert_eq!(b.remaining_usd.value, Some(0.0));
}

#[tokio::test]
async fn month_of_a_budget_follows_the_utc_offset() {
    let w = World::new().await;
    let acc = w.account("Main", "anthropic", Some(100.0)).await;
    // 22:00 UTC on Feb 28 is already March at +05:30.
    w.usage(UsageSeed::ok(acc, "2026-02-28T22:00:00Z", 9.0))
        .await;
    let offset = UtcOffset::from_minutes(330).unwrap();
    let r = w
        .svc
        .resolve(aai_analytics::RangePreset::ThisMonth.into(), offset)
        .unwrap();
    let list = w
        .svc
        .account_resources(&Filter::default(), &r)
        .await
        .unwrap();
    assert_eq!(list[0].budget.spend_usd.value, Some(9.0));
    assert_eq!(list[0].budget.month.start, at("2026-02-28T18:30:00Z"));
    let utc = w
        .svc
        .resolve(aai_analytics::RangePreset::ThisMonth.into(), UtcOffset::UTC)
        .unwrap();
    let list = w
        .svc
        .account_resources(&Filter::default(), &utc)
        .await
        .unwrap();
    assert_eq!(list[0].budget.spend_usd.value, None);
}

#[tokio::test]
async fn fallbacks_and_model_switches_come_from_the_event_log() {
    let w = World::new().await;
    let ada = w.employee("Ada", None).await;
    let a1 = w.account("A1", "anthropic", None).await;
    let a2 = w.account("A2", "openai", None).await;
    w.event(
        "model_fallback",
        "2026-03-05T10:00:00Z",
        json!({"from": {"account_id": a1, "model": "m1"}, "to": {"account_id": a2, "model": "m2"},
               "reason": "rate_limited", "employee_id": ada, "task_id": null}),
    )
    .await;
    w.event(
        "model_fallback",
        "2026-03-06T10:00:00Z",
        json!({"from": {"account_id": a1, "model": "m1"}, "to": {"account_id": a2, "model": "m2"},
               "reason": "rate_limited", "employee_id": null, "task_id": null}),
    )
    .await;
    w.event(
        "agent_model_switched",
        "2026-03-07T10:00:00Z",
        json!({"from": {"account_id": a2, "model_id": "m2", "provider": "OpenAI"},
               "to": {"account_id": a1, "model_id": "m1", "provider": "Anthropic"},
               "reason": {"type": "usage_limit", "detail": "x"}, "employee_id": ada, "company_id": w.company}),
    )
    .await;
    w.event(
        "model_fallback",
        "2026-04-05T10:00:00Z",
        json!({"reason": "later"}),
    )
    .await;

    let all = w.svc.switches(&Filter::default(), &march()).await.unwrap();
    assert_eq!(all.fallbacks.value, Some(2));
    assert_eq!(all.model_switches.value, Some(1));
    assert_eq!(all.recent[0].kind, SwitchKind::ModelSwitch);
    assert_eq!(all.recent[0].reason.as_deref(), Some("usage_limit"));
    assert_eq!(all.recent[0].to_model.as_deref(), Some("m1"));
    assert_eq!(all.by_reason[0].count, 2);
    assert!(
        all.fallbacks
            .coverage
            .note
            .as_deref()
            .is_some_and(|n| n.contains("event log"))
    );

    let scoped = w
        .svc
        .switches(&Filter::company(w.company), &march())
        .await
        .unwrap();
    assert_eq!(scoped.fallbacks.value, Some(1));
    assert_eq!(
        scoped.excluded_unattributed, 1,
        "the event without an employee is reported as excluded"
    );
    let by_model = w
        .svc
        .switches(
            &Filter {
                model: Some("m9".into()),
                ..Filter::default()
            },
            &march(),
        )
        .await
        .unwrap();
    assert_eq!(by_model.fallbacks.value, Some(0));
}

#[tokio::test]
async fn router_statistics_are_reported_with_their_limits() {
    let w = World::new().await;
    let acc = w.account("Main", "anthropic", None).await;
    sqlx::query(
        "INSERT INTO router_model_stats (account_id, model_id, task_kind, requests, successes, total_latency_ms,
                                         known_cost_usd, verified_passes, verified_failures, updated_at)
         VALUES (?, 'm1', 'rust_development', 10, 8, 4000, 1.25, 3, 1, ?), (?, 'm2', 'research', 2, 0, 0, 0, 0, 0, ?)",
    )
    .bind(acc.to_string())
    .bind(aai_storage::ts(now()))
    .bind(acc.to_string())
    .bind(aai_storage::ts(now()))
    .execute(w.pool())
    .await
    .unwrap();
    let q = w.svc.model_quality(&Filter::default()).await.unwrap();
    assert_eq!(q.len(), 2);
    assert_eq!(q[0].success_rate.value, Some(0.8));
    assert_eq!(q[0].mean_latency_ms.value, Some(500.0));
    assert_eq!(q[0].verification_pass_rate.value, Some(0.75));
    assert_eq!(q[0].known_cost_usd.value, Some(1.25));
    assert!(
        q[0].known_cost_usd.lower_bound,
        "the router does not record how many costs were missing"
    );
    assert_eq!(q[1].mean_latency_ms.value, None);
    assert_eq!(
        q[1].verification_pass_rate.value, None,
        "no verification yet: unknown, not 0%"
    );
    assert_eq!(q[1].known_cost_usd.value, None);
    let one = w
        .svc
        .model_quality(&Filter {
            task_kind: Some("research".into()),
            ..Filter::default()
        })
        .await
        .unwrap();
    assert_eq!(one.len(), 1);
}
