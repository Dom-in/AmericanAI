//! Usage, cost coverage, bucketing, errors and latency from `model_usage`.

use crate::seed::{TaskSeed, UsageSeed, World, at, march, range};
use aai_analytics::resources::usage::{FailureClass, UsageGroup};
use aai_analytics::{Basis, Bucket, Filter, Page, TimeRange, UtcOffset};

mod buckets;
mod failures;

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
