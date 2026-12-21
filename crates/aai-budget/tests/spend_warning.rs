//! Spend warnings at 70% and 85% of a money cap: known spend only, told once
//! per threshold and period, honest about unpriced use.

mod common;

use aai_budget::{BudgetError, Limit, Period};
use aai_security::{Actor, CompanyScope, Role};
use common::{Fixture, Use, at, dollars, micros};

async fn monthly_cap(f: &Fixture) {
    f.cap(f.company_scope(), Period::Monthly, dollars(100))
        .await;
}

#[tokio::test]
async fn nothing_under_seventy_percent() {
    let f = Fixture::new().await;
    monthly_cap(&f).await;
    f.spend(f.alice, 69.99).await;
    assert!(f.gate.spend_warnings(f.company).await.unwrap().is_empty());
    assert!(f.gate.spend_warnings_to_notify().await.unwrap().is_empty());
}

#[tokio::test]
async fn seventy_then_eighty_five_each_notified_once() {
    let f = Fixture::new().await;
    monthly_cap(&f).await;
    f.spend(f.alice, 70.0).await;

    let shown = f.gate.spend_warnings(f.company).await.unwrap();
    assert_eq!(shown.len(), 1);
    let w = &shown[0];
    assert_eq!((w.threshold, w.known_pct), (70, 70));
    assert_eq!(
        (w.spent_micros, w.cap_micros),
        (micros(70.0), micros(100.0))
    );
    assert_eq!(w.unpriced_requests, 0);
    assert_eq!(w.span.start, at("2026-03-01T00:00:00Z"));

    let told = f.gate.spend_warnings_to_notify().await.unwrap();
    assert_eq!(told.len(), 1);
    assert!(f.gate.spend_warnings_to_notify().await.unwrap().is_empty());
    // Notifying does not close the notice in the app.
    assert_eq!(f.gate.spend_warnings(f.company).await.unwrap().len(), 1);

    f.spend(f.bob, 15.5).await;
    let told = f.gate.spend_warnings_to_notify().await.unwrap();
    assert_eq!(told.len(), 1);
    assert_eq!((told[0].threshold, told[0].known_pct), (85, 85));
    assert!(f.gate.spend_warnings_to_notify().await.unwrap().is_empty());
}

#[tokio::test]
async fn jumping_past_both_tells_only_the_higher_once() {
    let f = Fixture::new().await;
    monthly_cap(&f).await;
    f.spend(f.alice, 90.0).await;
    let told = f.gate.spend_warnings_to_notify().await.unwrap();
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].threshold, 85);
    assert!(f.gate.spend_warnings_to_notify().await.unwrap().is_empty());
}

#[tokio::test]
async fn unpriced_use_is_reported_never_estimated() {
    let f = Fixture::new().await;
    monthly_cap(&f).await;
    f.spend(f.alice, 72.0).await;
    f.usage(Use {
        at: "2026-03-11T09:00:00Z",
        employee: Some(f.alice),
        task: None,
        cost: None,
        tokens: Some((1_000, 500)),
        success: true,
    })
    .await;
    let w = &f.gate.spend_warnings(f.company).await.unwrap()[0];
    assert_eq!((w.threshold, w.known_pct), (70, 72));
    assert_eq!(w.spent_micros, micros(72.0));
    assert_eq!(w.unpriced_requests, 1);
    assert_eq!(
        w.message(),
        "The company's monthly money cap is at least 72% used (72.00 USD of 100.00 USD); \
         some use has no known price"
    );

    // Unpriced use alone never makes a warning: there is no known share.
    let g = Fixture::new().await;
    monthly_cap(&g).await;
    g.usage(Use {
        at: "2026-03-11T09:00:00Z",
        employee: Some(g.alice),
        task: None,
        cost: None,
        tokens: Some((1_000_000, 500_000)),
        success: true,
    })
    .await;
    assert!(g.gate.spend_warnings(g.company).await.unwrap().is_empty());
}

#[tokio::test]
async fn employee_caps_warn_on_their_own_and_token_caps_never() {
    let f = Fixture::new().await;
    monthly_cap(&f).await;
    f.cap(f.alice_scope(), Period::Daily, dollars(10)).await;
    f.cap(
        f.company_scope(),
        Period::Monthly,
        Limit::Tokens { tokens: 100 },
    )
    .await;
    f.usage(Use {
        at: "2026-03-15T09:00:00Z",
        employee: Some(f.alice),
        task: None,
        cost: Some(8.6),
        tokens: Some((100, 50)),
        success: true,
    })
    .await;
    let shown = f.gate.spend_warnings(f.company).await.unwrap();
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert_eq!(shown[0].cap.scope, f.alice_scope());
    assert_eq!(shown[0].cap.period, Period::Daily);
    assert_eq!(shown[0].threshold, 85);
    assert_eq!(
        shown[0].message(),
        "An employee's daily money cap is 86% used (8.60 USD of 10.00 USD)"
    );
}

#[tokio::test]
async fn a_new_period_warns_again() {
    let f = Fixture::new().await;
    monthly_cap(&f).await;
    f.spend(f.alice, 75.0).await;
    let w = f.gate.spend_warnings(f.company).await.unwrap().remove(0);
    assert_eq!(f.gate.spend_warnings_to_notify().await.unwrap().len(), 1);
    f.gate
        .dismiss_spend_warning(w.cap.id, w.span.start, w.threshold, &f.owner)
        .await
        .unwrap();
    assert!(f.gate.spend_warnings(f.company).await.unwrap().is_empty());

    f.set_now("2026-04-15T12:00:00Z");
    f.usage(Use {
        at: "2026-04-10T09:00:00Z",
        employee: Some(f.alice),
        task: None,
        cost: Some(71.0),
        tokens: Some((100, 50)),
        success: true,
    })
    .await;
    assert_eq!(f.gate.spend_warnings(f.company).await.unwrap().len(), 1);
    assert_eq!(f.gate.spend_warnings_to_notify().await.unwrap().len(), 1);
}

#[tokio::test]
async fn closing_a_notice_hides_it_and_lower_ones_but_not_the_next() {
    let f = Fixture::new().await;
    monthly_cap(&f).await;
    f.spend(f.alice, 71.0).await;
    let w = f.gate.spend_warnings(f.company).await.unwrap().remove(0);
    f.gate
        .dismiss_spend_warning(w.cap.id, w.span.start, 70, &f.owner)
        .await
        .unwrap();
    // Closed in the app before the notifier ran: no notification either.
    assert!(f.gate.spend_warnings(f.company).await.unwrap().is_empty());
    assert!(f.gate.spend_warnings_to_notify().await.unwrap().is_empty());
    // Closing twice is fine.
    f.gate
        .dismiss_spend_warning(w.cap.id, w.span.start, 70, &f.owner)
        .await
        .unwrap();

    f.spend(f.bob, 20.0).await;
    let shown = f.gate.spend_warnings(f.company).await.unwrap();
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].threshold, 85);
}

#[tokio::test]
async fn closing_needs_a_person_of_the_company_and_a_real_threshold() {
    let (f, authority) = Fixture::locked().await;
    monthly_cap(&f).await;
    f.spend(f.alice, 80.0).await;
    let w = f.gate.spend_warnings(f.company).await.unwrap().remove(0);

    let e = f
        .gate
        .dismiss_spend_warning(w.cap.id, w.span.start, 70, &Actor::System)
        .await
        .unwrap_err();
    assert!(matches!(e, BudgetError::PermissionDenied(_)), "{e}");

    let stranger = f
        .person(
            &authority,
            "Stranger",
            Role::Manager,
            CompanyScope::only([f.other_company]),
        )
        .await;
    let e = f
        .gate
        .dismiss_spend_warning(w.cap.id, w.span.start, 70, &stranger)
        .await
        .unwrap_err();
    assert!(matches!(e, BudgetError::PermissionDenied(_)), "{e}");

    let e = f
        .gate
        .dismiss_spend_warning(w.cap.id, w.span.start, 50, &f.owner)
        .await
        .unwrap_err();
    assert!(matches!(e, BudgetError::Invalid(_)), "{e}");

    let e = f
        .gate
        .dismiss_spend_warning(w.cap.id, at("2026-03-02T00:00:00Z"), 70, &f.owner)
        .await
        .unwrap_err();
    assert!(matches!(e, BudgetError::Invalid(_)), "{e}");

    assert_eq!(f.gate.spend_warnings(f.company).await.unwrap().len(), 1);
}
