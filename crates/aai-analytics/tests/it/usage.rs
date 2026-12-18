//! Usage, cost coverage, bucketing, errors and latency from `model_usage`.

use crate::seed::{TaskSeed, UsageSeed, World, at, march, range};
use aai_analytics::resources::usage::{FailureClass, UsageGroup};
use aai_analytics::{Basis, Bucket, Filter, Page, TimeRange, UtcOffset};

#[tokio::test]
async fn unknown_costs_make_the_total_a_lower_bound_with_coverage() {
    let w = World::new().await;
    let acc = w.account("Main", "anthropic", None).await;
    for day in 1..=4 {
        w.usage(UsageSeed::ok(
            acc,
            &format!("2026-03-0{day}T10:00:00Z"),
            0.25,
        ))
        .await;
    }
    w.usage(UsageSeed::unpriced(acc, "2026-03-05T10:00:00Z"))
        .await;
    w.usage(UsageSeed::unpriced(acc, "2026-03-06T10:00:00Z"))
        .await;
    w.usage(UsageSeed::failed(
        acc,
        "2026-03-07T10:00:00Z",
        "rate_limited",
    ))
    .await;

    let f = w
        .svc
        .usage_totals(&Filter::default(), &march())
        .await
        .unwrap();
    assert_eq!(f.requests.value, Some(7));
    assert_eq!(f.failed.value, Some(1));
    assert_eq!(f.cost_usd.value, Some(1.0), "the known subtotal");
    assert!(
        f.cost_usd.lower_bound,
        "a subtotal over known rows is a lower bound"
    );
    assert_eq!(
        (f.cost_usd.coverage.known, f.cost_usd.coverage.total),
        (4, 6)
    );
    assert_eq!(f.cost_usd.basis, Basis::Computed { records: 4 });
    assert!(
        f.cost_usd
            .coverage
            .note
            .as_deref()
            .is_some_and(|n| n.contains("1 failed request")),
        "failed requests without a cost are stated, not hidden: {:?}",
        f.cost_usd.coverage
    );
    // Tokens were reported for every successful request: exact.
    assert_eq!(f.input_tokens.value, Some(6000));
    assert!(!f.input_tokens.lower_bound);
    assert_eq!(f.error_rate.value, Some(1.0 / 7.0));
}

#[tokio::test]
async fn fully_costed_usage_is_exact_and_fully_unpriced_usage_is_unknown() {
    let w = World::new().await;
    let priced = w.account("Priced", "openai", None).await;
    let unpriced = w.account("Unpriced", "openrouter", None).await;
    w.usage(UsageSeed::ok(priced, "2026-03-02T10:00:00Z", 0.5))
        .await;
    w.usage(UsageSeed::ok(priced, "2026-03-03T10:00:00Z", 1.5))
        .await;
    w.usage(UsageSeed::unpriced(unpriced, "2026-03-03T10:00:00Z"))
        .await;

    let rows = w
        .svc
        .usage_breakdown(
            &Filter::default(),
            &march(),
            UsageGroup::Account,
            Page::default(),
        )
        .await
        .unwrap();
    assert_eq!(rows.total, 2);
    let by_label = |name: &str| {
        rows.items
            .iter()
            .find(|r| r.label.as_deref() == Some(name))
            .unwrap()
    };
    let p = &by_label("Priced").figures;
    assert_eq!(p.cost_usd.value, Some(2.0));
    assert!(!p.cost_usd.lower_bound);
    assert!(p.cost_usd.coverage.is_complete());
    let u = &by_label("Unpriced").figures;
    assert_eq!(u.cost_usd.value, None, "no costed request: unknown, not $0");
    assert_eq!(
        (u.cost_usd.coverage.known, u.cost_usd.coverage.total),
        (0, 1)
    );
    assert!(
        u.cost_usd
            .unknown_reason()
            .is_some_and(|r| r.contains("not recorded for any"))
    );
}

#[tokio::test]
async fn local_models_are_reported_as_no_api_cost_not_as_free() {
    let w = World::new().await;
    let local = w.account("Workstation", "ollama", None).await;
    w.model(local, "llama-local", "local").await;
    let cloud = w.account("Cloud", "anthropic", None).await;
    w.model(cloud, "model-a", "provider").await;
    for h in 10..13 {
        w.usage(UsageSeed::ok(local, &format!("2026-03-02T{h}:00:00Z"), 0.0).model("llama-local"))
            .await;
    }
    w.usage(UsageSeed::ok(cloud, "2026-03-02T10:00:00Z", 0.75))
        .await;

    let f = w
        .svc
        .usage_totals(&Filter::default(), &march())
        .await
        .unwrap();
    assert_eq!(f.local_requests.value, Some(3));
    assert_eq!(f.cost_usd.value, Some(0.75));
    let rows = w
        .svc
        .usage_breakdown(
            &Filter::default(),
            &march(),
            UsageGroup::AccountModel,
            Page::default(),
        )
        .await
        .unwrap();
    let local_row = rows
        .items
        .iter()
        .find(|r| r.model.as_deref() == Some("llama-local"))
        .unwrap();
    assert_eq!(local_row.figures.local_requests.value, Some(3));
    assert_eq!(local_row.figures.cost_usd.value, Some(0.0));
    let cloud_row = rows
        .items
        .iter()
        .find(|r| r.model.as_deref() == Some("model-a"))
        .unwrap();
    assert_eq!(cloud_row.figures.local_requests.value, Some(0));
}

#[tokio::test]
async fn filters_restrict_by_every_dimension() {
    let w = World::new().await;
    let other_company = aai_core::id::CompanyId::new();
    w.company_row(other_company, "Other", None).await;
    let eng = w.department("Engineering").await;
    let ada = w.employee("Ada", Some(eng)).await;
    let bob = w.employee("Bob", None).await;
    let outsider = w.employee_in(other_company, "Eve", None).await;
    let project = w.project("Apollo", "active", "2026-02-01T00:00:00Z").await;
    let mut seed = TaskSeed::new("Build", "in_progress").project(project);
    seed.kind = Some("rust_development".into());
    let task = w.task(seed).await;
    let a1 = w.account("A1", "anthropic", None).await;
    let a2 = w.account("A2", "openai", None).await;

    w.usage(
        UsageSeed::ok(a1, "2026-03-02T10:00:00Z", 1.0)
            .employee(ada)
            .task(task),
    )
    .await;
    w.usage(
        UsageSeed::ok(a1, "2026-03-02T11:00:00Z", 2.0)
            .employee(bob)
            .model("model-b"),
    )
    .await;
    w.usage(UsageSeed::ok(a2, "2026-03-02T12:00:00Z", 4.0).employee(outsider))
        .await;
    w.usage(UsageSeed::ok(a2, "2026-03-02T13:00:00Z", 8.0))
        .await; // no employee, no task
    w.usage(UsageSeed::ok(a2, "2026-03-02T14:00:00Z", 16.0).task(task))
        .await; // company via task only
    w.usage(UsageSeed::ok(a1, "2026-04-02T10:00:00Z", 32.0).employee(ada))
        .await; // outside the range

    let cost = |f: Filter| {
        let svc = w.svc.clone();
        async move { svc.usage_totals(&f, &march()).await.unwrap().cost_usd.value }
    };
    assert_eq!(cost(Filter::default()).await, Some(31.0));
    assert_eq!(
        cost(Filter::company(w.company)).await,
        Some(19.0),
        "via employee or, failing that, task"
    );
    assert_eq!(cost(Filter::company(other_company)).await, Some(4.0));
    assert_eq!(
        cost(Filter {
            department: Some(eng),
            ..Filter::default()
        })
        .await,
        Some(1.0)
    );
    assert_eq!(
        cost(Filter {
            project: Some(project),
            ..Filter::default()
        })
        .await,
        Some(17.0)
    );
    assert_eq!(
        cost(Filter {
            employee: Some(bob),
            ..Filter::default()
        })
        .await,
        Some(2.0)
    );
    assert_eq!(
        cost(Filter {
            provider: Some("openai".into()),
            ..Filter::default()
        })
        .await,
        Some(28.0)
    );
    assert_eq!(
        cost(Filter {
            account: Some(a1),
            ..Filter::default()
        })
        .await,
        Some(3.0)
    );
    assert_eq!(
        cost(Filter {
            model: Some("model-b".into()),
            ..Filter::default()
        })
        .await,
        Some(2.0)
    );
    assert_eq!(
        cost(Filter {
            task_kind: Some("rust_development".into()),
            ..Filter::default()
        })
        .await,
        Some(17.0)
    );
    assert_eq!(
        cost(Filter {
            company: Some(w.company),
            account: Some(a2),
            ..Filter::default()
        })
        .await,
        Some(16.0)
    );

    // Grouping keeps unattributed requests in a row of their own.
    let by_employee = w
        .svc
        .usage_breakdown(
            &Filter::default(),
            &march(),
            UsageGroup::Employee,
            Page::default(),
        )
        .await
        .unwrap();
    let none = by_employee.items.iter().find(|r| r.key.is_none()).unwrap();
    assert_eq!(none.figures.cost_usd.value, Some(24.0));
    let by_project = w
        .svc
        .usage_breakdown(
            &Filter::default(),
            &march(),
            UsageGroup::Project,
            Page::default(),
        )
        .await
        .unwrap();
    let apollo = by_project
        .items
        .iter()
        .find(|r| r.label.as_deref() == Some("Apollo"))
        .unwrap();
    assert_eq!(apollo.figures.requests.value, Some(2));
    for group in [
        UsageGroup::Provider,
        UsageGroup::Model,
        UsageGroup::Department,
        UsageGroup::Purpose,
        UsageGroup::TaskKind,
    ] {
        let rows = w
            .svc
            .usage_breakdown(&Filter::default(), &march(), group, Page::default())
            .await
            .unwrap();
        let total: u64 = rows
            .items
            .iter()
            .map(|r| r.figures.requests.value.unwrap())
            .sum();
        assert_eq!(
            total, 5,
            "{group:?} must account for every request exactly once"
        );
    }
    // Paging.
    let page = w
        .svc
        .usage_breakdown(
            &Filter::default(),
            &march(),
            UsageGroup::Employee,
            Page::new(1, 1),
        )
        .await
        .unwrap();
    assert_eq!((page.items.len(), page.total), (1, 4));
}

#[tokio::test]
async fn day_buckets_follow_the_utc_offset_and_include_empty_days() {
    let w = World::new().await;
    let acc = w.account("Main", "anthropic", None).await;
    // 20:00 UTC on the 9th is the 10th at +05:30 and still the 9th at -08:00.
    w.usage(UsageSeed::ok(acc, "2026-03-09T20:00:00Z", 1.0))
        .await;
    // 03:00 UTC on the 12th is the 12th at +05:30 and the 11th at -08:00.
    w.usage(UsageSeed::ok(acc, "2026-03-12T03:00:00Z", 2.0))
        .await;

    for (minutes, expected) in [
        (
            330,
            [
                ("2026-03-09", None),
                ("2026-03-10", Some(1.0)),
                ("2026-03-11", None),
                ("2026-03-12", Some(2.0)),
            ],
        ),
        (
            0,
            [
                ("2026-03-09", Some(1.0)),
                ("2026-03-10", None),
                ("2026-03-11", None),
                ("2026-03-12", Some(2.0)),
            ],
        ),
        (
            -480,
            [
                ("2026-03-09", Some(1.0)),
                ("2026-03-10", None),
                ("2026-03-11", Some(2.0)),
                ("2026-03-12", None),
            ],
        ),
    ] {
        let offset = UtcOffset::from_minutes(minutes).unwrap();
        // Local days 9..=12 at this offset.
        let start = offset.to_utc(at("2026-03-09T00:00:00Z").naive_utc());
        let end = offset.to_utc(at("2026-03-13T00:00:00Z").naive_utc());
        let r = TimeRange::new(start, end, offset).unwrap();
        let series = w
            .svc
            .usage_series(&Filter::default(), &r, Bucket::Day)
            .await
            .unwrap();
        let got: Vec<(&str, Option<f64>)> = series
            .iter()
            .map(|p| (p.bucket.key.as_str(), p.figures.cost_usd.value))
            .collect();
        assert_eq!(got, expected, "offset {minutes}");
        // An empty day is present, with a real count of zero and no invented cost.
        let empty = series
            .iter()
            .find(|p| p.figures.requests.value == Some(0))
            .unwrap();
        assert_eq!(empty.figures.cost_usd.value, None);
    }
}

#[tokio::test]
async fn hour_week_and_month_buckets_match_between_sql_and_rust() {
    let w = World::new().await;
    let acc = w.account("Main", "anthropic", None).await;
    let stamps = [
        "2026-01-31T23:30:00Z", // February at +05:30, January at UTC
        "2026-02-01T00:10:00Z",
        "2026-02-28T22:00:00Z", // March at +05:30
        "2026-03-01T07:59:59Z", // still February at -08:00
        "2026-03-15T22:00:00Z", // Sunday; Monday at +05:30
        "2026-03-16T00:00:00Z",
        "2026-12-31T23:59:59Z",
    ];
    for s in stamps {
        w.usage(UsageSeed::ok(acc, s, 1.0)).await;
    }
    for minutes in [0, 330, -480, 765, -210] {
        let offset = UtcOffset::from_minutes(minutes).unwrap();
        let r = TimeRange::new(
            at("2026-01-01T00:00:00Z"),
            at("2027-01-02T00:00:00Z"),
            offset,
        )
        .unwrap();
        for bucket in [Bucket::Day, Bucket::Week, Bucket::Month] {
            let series = w
                .svc
                .usage_series(&Filter::default(), &r, bucket)
                .await
                .unwrap();
            // Every request lands in exactly the bucket whose span contains it.
            let total: u64 = series
                .iter()
                .map(|p| p.figures.requests.value.unwrap())
                .sum();
            assert_eq!(total, stamps.len() as u64, "{bucket:?} at {minutes}");
            for p in &series {
                let inside = stamps
                    .iter()
                    .filter(|s| at(s) >= p.bucket.start && at(s) < p.bucket.end)
                    .count() as u64;
                assert_eq!(
                    p.figures.requests.value,
                    Some(inside),
                    "{bucket:?} {} at {minutes}",
                    p.bucket.key
                );
            }
        }
    }
    // Month boundary in detail: at +05:30, 2026-02-28T22:00Z belongs to March.
    let offset = UtcOffset::from_minutes(330).unwrap();
    let r = TimeRange::new(
        at("2026-02-01T00:00:00Z"),
        at("2026-03-20T00:00:00Z"),
        offset,
    )
    .unwrap();
    let months = w
        .svc
        .usage_series(&Filter::default(), &r, Bucket::Month)
        .await
        .unwrap();
    let keys: Vec<(&str, u64)> = months
        .iter()
        .map(|p| (p.bucket.key.as_str(), p.figures.requests.value.unwrap()))
        .collect();
    assert_eq!(keys, [("2026-02", 1), ("2026-03", 4)]);

    // Hours with a half-hour offset.
    let r = TimeRange::new(
        at("2026-03-15T21:30:00Z"),
        at("2026-03-16T00:30:00Z"),
        offset,
    )
    .unwrap();
    let hours = w
        .svc
        .usage_series(&Filter::default(), &r, Bucket::Hour)
        .await
        .unwrap();
    let keys: Vec<(&str, u64)> = hours
        .iter()
        .map(|p| (p.bucket.key.as_str(), p.figures.requests.value.unwrap()))
        .collect();
    assert_eq!(
        keys,
        [
            ("2026-03-16T03", 1),
            ("2026-03-16T04", 0),
            ("2026-03-16T05", 1)
        ]
    );
}

#[tokio::test]
async fn error_rate_by_failure_class() {
    let w = World::new().await;
    let acc = w.account("Main", "anthropic", None).await;
    for i in 0..6 {
        w.usage(UsageSeed::ok(acc, &format!("2026-03-02T1{i}:00:00Z"), 0.1))
            .await;
    }
    for (i, kind) in [
        "rate_limited",
        "rate_limited",
        "timeout",
        "auth",
        "brand_new_kind",
    ]
    .iter()
    .enumerate()
    {
        w.usage(UsageSeed::failed(
            acc,
            &format!("2026-03-03T1{i}:00:00Z"),
            kind,
        ))
        .await;
    }
    let e = w
        .svc
        .error_breakdown(&Filter::default(), &march())
        .await
        .unwrap();
    assert_eq!(e.requests.value, Some(11));
    assert_eq!(e.failed.value, Some(5));
    assert_eq!(e.error_rate.value, Some(5.0 / 11.0));
    assert_eq!(e.by_kind[0].kind.as_deref(), Some("rate_limited"));
    assert_eq!(e.by_kind[0].count, 2);
    assert_eq!(e.by_kind[0].last_at, Some(at("2026-03-03T11:00:00Z")));
    let class = |c: FailureClass| e.by_class.iter().find(|r| r.class == c).map(|r| r.count);
    assert_eq!(class(FailureClass::Transient), Some(3));
    assert_eq!(class(FailureClass::AccountUnavailable), Some(1));
    assert_eq!(
        class(FailureClass::Unclassified),
        Some(1),
        "an unknown kind is not forced into a class"
    );
    assert_eq!(class(FailureClass::Fatal), None);
}

#[tokio::test]
async fn latency_percentiles_come_from_successful_requests_only() {
    let w = World::new().await;
    let acc = w.account("Main", "anthropic", None).await;
    // 100 successful requests with latencies 10, 20, ..., 1000 ms.
    let mut tx = w.pool().begin().await.unwrap();
    for i in 1..=100i64 {
        sqlx::query(
            "INSERT INTO model_usage (id, at, account_id, model_id, latency_ms, success) VALUES (?, ?, ?, 'm', ?, 1)",
        )
        .bind(crate::seed::new_id())
        .bind(aai_storage::ts(at("2026-03-02T10:00:00Z") + chrono::Duration::seconds(i)))
        .bind(acc.to_string())
        .bind(i * 10)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
    // A slow failure must not move the percentiles.
    w.usage(UsageSeed::failed(acc, "2026-03-02T11:00:00Z", "timeout").latency(60_000))
        .await;

    let l = w.svc.latency(&Filter::default(), &march()).await.unwrap();
    let d = l.value.unwrap();
    assert_eq!(d.count, 100);
    assert_eq!(
        (d.min, d.p50, d.p90, d.p95, d.p99, d.max),
        (10.0, 500.0, 900.0, 950.0, 990.0, 1000.0)
    );
    assert_eq!(d.mean, 505.0);
    assert_eq!(l.basis, Basis::Computed { records: 100 });

    let none = w
        .svc
        .latency(
            &Filter::default(),
            &range("2025-01-01T00:00:00Z", "2025-02-01T00:00:00Z"),
        )
        .await
        .unwrap();
    assert_eq!(none.value, None);
}
