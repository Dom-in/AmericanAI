//! The check before a model call: thresholds, scopes, periods, unpriced usage.

mod common;

use aai_budget::{BlockReason, Decision, Estimate, IncidentKind, Limit, Origin, Period, Scope};
use common::{Fixture, Use, at, dollars};

fn priced(dollars: f64) -> Estimate {
    Estimate::from_usd(Some(dollars), 100).unwrap()
}

const FREE: Estimate = Estimate {
    cost_micros: Some(0),
    tokens: 0,
};

#[tokio::test]
async fn without_caps_everything_is_allowed() {
    let f = Fixture::new().await;
    f.spend(f.alice, 1000.0).await;
    let d = f
        .gate
        .check(
            f.company,
            Some(f.alice),
            Origin::Unattended,
            Estimate::from_usd(None, 5).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(d, Decision::Allow);
}

#[tokio::test]
async fn warns_at_80_percent_and_records_one_incident() {
    let f = Fixture::new().await;
    f.cap(f.company_scope(), Period::Monthly, dollars(10)).await;
    f.spend(f.alice, 7.0).await;
    let d = f
        .gate
        .check(f.company, Some(f.alice), Origin::Unattended, FREE)
        .await
        .unwrap();
    assert_eq!(d, Decision::Allow, "70% is below the warning");

    f.spend(f.bob, 1.5).await;
    let first = f
        .gate
        .check(f.company, Some(f.alice), Origin::Unattended, FREE)
        .await
        .unwrap();
    let Decision::Warn {
        pct,
        owner_exempt,
        incidents,
    } = first
    else {
        panic!("{first:?}")
    };
    assert_eq!(pct, 85);
    assert!(!owner_exempt);
    assert_eq!(incidents.len(), 1);
    assert!(incidents[0].newly_opened);

    let again = f
        .gate
        .check(f.company, Some(f.alice), Origin::Unattended, FREE)
        .await
        .unwrap();
    let Decision::Warn {
        incidents: again, ..
    } = again
    else {
        panic!()
    };
    assert_eq!(again[0].id, incidents[0].id);
    assert!(
        !again[0].newly_opened,
        "one notification per cap per period"
    );
    assert_eq!(f.count("budget_incidents").await, 1);
    let inc = f.gate.incident(incidents[0].id).await.unwrap();
    assert_eq!(inc.kind, IncidentKind::Warning);
    assert_eq!(inc.used_units, 8_500_000);
}

#[tokio::test]
async fn blocks_unattended_work_at_the_cap_until_the_month_ends() {
    let f = Fixture::new().await;
    f.cap(f.company_scope(), Period::Monthly, dollars(10)).await;
    f.spend(f.alice, 10.0).await;
    let d = f
        .gate
        .check(f.company, Some(f.bob), Origin::Unattended, FREE)
        .await
        .unwrap();
    let Decision::Block {
        reason,
        resumes_at,
        incidents,
    } = d
    else {
        panic!("{d:?}")
    };
    assert_eq!(resumes_at, Some(at("2026-04-01T00:00:00Z")));
    assert!(matches!(
        reason,
        BlockReason::CapReached {
            used_units: 10_000_000,
            ..
        }
    ));
    assert!(
        reason
            .message()
            .contains("company's monthly cap of 10.00 USD"),
        "{}",
        reason.message()
    );
    assert_eq!(
        f.gate.incident(incidents[0].id).await.unwrap().kind,
        IncidentKind::HardStop
    );

    // Next month the cap starts again.
    f.set_now("2026-04-01T00:00:01Z");
    let d = f
        .gate
        .check(f.company, Some(f.bob), Origin::Unattended, FREE)
        .await
        .unwrap();
    assert_eq!(d, Decision::Allow);
}

#[tokio::test]
async fn the_owners_chat_is_warned_never_blocked_and_opens_no_incident() {
    let f = Fixture::new().await;
    f.cap(f.company_scope(), Period::Monthly, dollars(10)).await;
    f.spend(f.alice, 12.0).await;
    let d = f
        .gate
        .check(f.company, None, Origin::Owner, priced(1.0))
        .await
        .unwrap();
    assert_eq!(
        d,
        Decision::Warn {
            pct: 130,
            owner_exempt: true,
            incidents: vec![]
        }
    );
    assert_eq!(f.count("budget_incidents").await, 0);
}

#[tokio::test]
async fn an_employee_cap_stops_only_that_employee() {
    let f = Fixture::new().await;
    f.cap(f.alice_scope(), Period::Monthly, dollars(2)).await;
    f.spend(f.alice, 2.0).await;
    let d = f
        .gate
        .check(f.company, Some(f.alice), Origin::Unattended, FREE)
        .await
        .unwrap();
    assert!(
        matches!(&d, Decision::Block { reason: BlockReason::CapReached { scope, .. }, .. }
        if *scope == Scope::employee(f.company, f.alice))
    );
    assert!(d.is_blocked());
    let d = f
        .gate
        .check(f.company, Some(f.bob), Origin::Unattended, FREE)
        .await
        .unwrap();
    assert_eq!(d, Decision::Allow);
    let d = f
        .gate
        .check(f.company, None, Origin::Unattended, FREE)
        .await
        .unwrap();
    assert_eq!(
        d,
        Decision::Allow,
        "work outside that employee is unaffected"
    );
}

#[tokio::test]
async fn usage_reaches_the_company_through_its_task_and_other_companies_do_not_count() {
    let f = Fixture::new().await;
    f.cap(f.company_scope(), Period::Monthly, dollars(5)).await;
    f.usage(Use {
        at: "2026-03-02T00:00:00Z",
        employee: None,
        task: Some(f.task),
        cost: Some(5.0),
        tokens: Some((1, 1)),
        success: true,
    })
    .await;
    let d = f
        .gate
        .check(f.company, None, Origin::Unattended, FREE)
        .await
        .unwrap();
    assert!(d.is_blocked(), "task-attributed usage counts: {d:?}");

    f.cap(Scope::company(f.other_company), Period::Monthly, dollars(5))
        .await;
    let d = f
        .gate
        .check(f.other_company, Some(f.outsider), Origin::Unattended, FREE)
        .await
        .unwrap();
    assert_eq!(d, Decision::Allow);
}

#[tokio::test]
async fn daily_caps_count_only_today_and_last_month_never_counts() {
    let f = Fixture::new().await;
    f.cap(f.alice_scope(), Period::Daily, dollars(1)).await;
    f.cap(f.alice_scope(), Period::Monthly, dollars(100)).await;
    f.usage(Use {
        at: "2026-02-28T23:59:59Z",
        employee: Some(f.alice),
        task: None,
        cost: Some(500.0),
        tokens: Some((1, 1)),
        success: true,
    })
    .await;
    f.usage(Use {
        at: "2026-03-14T10:00:00Z",
        employee: Some(f.alice),
        task: None,
        cost: Some(1.0),
        tokens: Some((1, 1)),
        success: true,
    })
    .await;
    let d = f
        .gate
        .check(f.company, Some(f.alice), Origin::Unattended, FREE)
        .await
        .unwrap();
    assert_eq!(d, Decision::Allow, "yesterday's dollar is not today's");
    f.usage(Use {
        at: "2026-03-15T08:00:00Z",
        employee: Some(f.alice),
        task: None,
        cost: Some(1.0),
        tokens: Some((1, 1)),
        success: true,
    })
    .await;
    let d = f
        .gate
        .check(f.company, Some(f.alice), Origin::Unattended, FREE)
        .await
        .unwrap();
    let Decision::Block { resumes_at, .. } = d else {
        panic!("{d:?}")
    };
    assert_eq!(resumes_at, Some(at("2026-03-16T00:00:00Z")));
}

#[tokio::test]
async fn an_estimate_that_would_pass_the_cap_is_blocked() {
    let f = Fixture::new().await;
    f.cap(f.company_scope(), Period::Monthly, dollars(10)).await;
    f.spend(f.alice, 9.0).await;
    let d = f
        .gate
        .check(f.company, Some(f.alice), Origin::Unattended, priced(1.5))
        .await
        .unwrap();
    let Decision::Block { reason, .. } = d else {
        panic!("{d:?}")
    };
    assert!(
        reason.message().contains("would exceed"),
        "{}",
        reason.message()
    );
    let d = f
        .gate
        .check(f.company, Some(f.alice), Origin::Unattended, priced(0.5))
        .await
        .unwrap();
    assert!(matches!(d, Decision::Warn { pct: 95, .. }), "{d:?}");
}

#[tokio::test]
async fn token_caps_count_input_and_output_tokens() {
    let f = Fixture::new().await;
    f.cap(
        f.alice_scope(),
        Period::Daily,
        Limit::Tokens { tokens: 1000 },
    )
    .await;
    f.usage(Use {
        at: "2026-03-15T01:00:00Z",
        employee: Some(f.alice),
        task: None,
        cost: None,
        tokens: Some((600, 300)),
        success: true,
    })
    .await;
    let unpriced_small = Estimate {
        cost_micros: None,
        tokens: 50,
    };
    let d = f
        .gate
        .check(f.company, Some(f.alice), Origin::Unattended, unpriced_small)
        .await
        .unwrap();
    assert!(
        matches!(d, Decision::Warn { pct: 95, .. }),
        "a token cap ignores prices: {d:?}"
    );
    let d = f
        .gate
        .check(
            f.company,
            Some(f.alice),
            Origin::Unattended,
            Estimate {
                cost_micros: None,
                tokens: 101,
            },
        )
        .await
        .unwrap();
    assert!(d.is_blocked());
}
