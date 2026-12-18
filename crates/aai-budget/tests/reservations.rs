//! Holding budget for runs in progress.

mod common;

use aai_budget::{BudgetError, Decision, Estimate, Origin, Period, ReservationId, ReserveRequest};
use chrono::Duration;
use common::{Fixture, Use, dollars};

fn est(dollars: f64) -> Estimate {
    Estimate::from_usd(Some(dollars), 1000).unwrap()
}

fn req(f: &Fixture, dollars: f64) -> ReserveRequest {
    ReserveRequest {
        company: f.company,
        employee: Some(f.alice),
        task: None,
        origin: Origin::Unattended,
        estimate: est(dollars),
        ttl: Duration::hours(2),
    }
}

#[tokio::test]
async fn a_reservation_holds_budget_against_other_runs() {
    let f = Fixture::new().await;
    f.cap(f.company_scope(), Period::Monthly, dollars(10)).await;
    let first = f.gate.reserve(req(&f, 6.0)).await.unwrap();
    assert_eq!(first.decision, Decision::Allow);
    assert!(first.reservation.is_some());

    let second = f
        .gate
        .reserve(ReserveRequest {
            employee: Some(f.bob),
            ..req(&f, 6.0)
        })
        .await
        .unwrap();
    assert!(second.decision.is_blocked(), "{:?}", second.decision);
    assert!(second.reservation.is_none(), "a blocked run holds nothing");
    assert_eq!(f.count("budget_reservations").await, 1);

    // Settling releases the hold.
    let s = f
        .gate
        .settle(first.reservation.unwrap(), est(0.0))
        .await
        .unwrap();
    assert!(!s.overran);
    assert!(s.reservation.settled_at.is_some());
    let third = f.gate.reserve(req(&f, 6.0)).await.unwrap();
    assert!(third.reservation.is_some());
}

#[tokio::test]
async fn a_hold_with_a_task_shrinks_as_the_run_records_usage() {
    let f = Fixture::new().await;
    f.cap(f.company_scope(), Period::Monthly, dollars(10)).await;
    let r = f
        .gate
        .reserve(ReserveRequest {
            task: Some(f.task),
            ..req(&f, 6.0)
        })
        .await
        .unwrap();
    assert!(r.reservation.is_some());
    // The run spends 4 of its 6 (after the reservation was made).
    f.usage(Use {
        at: "2026-03-15T12:00:00Z",
        employee: Some(f.alice),
        task: Some(f.task),
        cost: Some(4.0),
        tokens: Some((10, 10)),
        success: true,
    })
    .await;
    // Used: 4 recorded + 2 still held = 6, so 4 more fits and 5 does not.
    let d = f
        .gate
        .check(f.company, Some(f.bob), Origin::Unattended, est(4.0))
        .await
        .unwrap();
    assert!(matches!(d, Decision::Warn { pct: 100, .. }), "{d:?}");
    let d = f
        .gate
        .check(f.company, Some(f.bob), Origin::Unattended, est(5.0))
        .await
        .unwrap();
    assert!(d.is_blocked(), "{d:?}");
}

#[tokio::test]
async fn a_run_checking_its_own_calls_is_not_counted_twice() {
    let f = Fixture::new().await;
    f.cap(f.company_scope(), Period::Monthly, dollars(10)).await;
    let id = f
        .gate
        .reserve(req(&f, 8.0))
        .await
        .unwrap()
        .reservation
        .unwrap();
    let inside = f.gate.check_within(id, est(1.0)).await.unwrap();
    assert_eq!(inside, Decision::Allow);
    let outside = f
        .gate
        .check(f.company, Some(f.bob), Origin::Unattended, est(3.0))
        .await
        .unwrap();
    assert!(outside.is_blocked());
}

#[tokio::test]
async fn an_expired_reservation_stops_holding_budget() {
    let f = Fixture::new().await;
    f.cap(f.company_scope(), Period::Monthly, dollars(10)).await;
    f.gate.reserve(req(&f, 9.0)).await.unwrap();
    assert!(
        f.gate
            .check(f.company, None, Origin::Unattended, est(2.0))
            .await
            .unwrap()
            .is_blocked()
    );
    f.set_now("2026-03-15T14:00:01Z");
    assert_eq!(
        f.gate
            .check(f.company, None, Origin::Unattended, est(2.0))
            .await
            .unwrap(),
        Decision::Allow
    );
}

#[tokio::test]
async fn an_unpriced_reservation_blocks_money_caps_unless_allowed() {
    let f = Fixture::new().await;
    // No cap yet: an unpriced run may reserve.
    let r = f
        .gate
        .reserve(ReserveRequest {
            estimate: Estimate {
                cost_micros: None,
                tokens: 10,
            },
            ..req(&f, 0.0)
        })
        .await
        .unwrap();
    assert!(r.reservation.is_some());
    f.cap(f.company_scope(), Period::Monthly, dollars(10)).await;
    let d = f
        .gate
        .check(f.company, Some(f.bob), Origin::Unattended, est(0.1))
        .await
        .unwrap();
    assert!(d.is_blocked(), "an open hold of unknown size: {d:?}");
    f.gate
        .set_allow_unpriced(f.company, true, &f.owner)
        .await
        .unwrap();
    let d = f
        .gate
        .check(f.company, Some(f.bob), Origin::Unattended, est(0.1))
        .await
        .unwrap();
    assert_eq!(d, Decision::Allow);
}

#[tokio::test]
async fn the_owner_can_always_reserve() {
    let f = Fixture::new().await;
    f.cap(f.company_scope(), Period::Monthly, dollars(1)).await;
    f.spend(f.alice, 5.0).await;
    let r = f
        .gate
        .reserve(ReserveRequest {
            origin: Origin::Owner,
            employee: None,
            ..req(&f, 1.0)
        })
        .await
        .unwrap();
    assert!(matches!(
        r.decision,
        Decision::Warn {
            owner_exempt: true,
            ..
        }
    ));
    let stored = f.gate.reservation(r.reservation.unwrap()).await.unwrap();
    assert_eq!(stored.origin, Origin::Owner);
    assert_eq!(stored.estimate, est(1.0));
    assert!(stored.actual.is_none());
}

#[tokio::test]
async fn settling_reports_overruns_and_is_done_once() {
    let f = Fixture::new().await;
    let id = f
        .gate
        .reserve(req(&f, 1.0))
        .await
        .unwrap()
        .reservation
        .unwrap();
    let s = f.gate.settle(id, est(1.5)).await.unwrap();
    assert!(s.overran);
    assert_eq!(s.reservation.actual, Some(est(1.5)));
    let e = f.gate.settle(id, est(1.5)).await.unwrap_err();
    assert!(matches!(e, BudgetError::Conflict(_)), "{e}");
    let e = f.gate.check_within(id, est(0.1)).await.unwrap_err();
    assert!(matches!(e, BudgetError::Conflict(_)), "{e}");
    let e = f
        .gate
        .settle(ReservationId::new(), est(0.0))
        .await
        .unwrap_err();
    assert!(matches!(e, BudgetError::NotFound { .. }), "{e}");
    let tokens_over = f
        .gate
        .reserve(req(&f, 1.0))
        .await
        .unwrap()
        .reservation
        .unwrap();
    let s = f
        .gate
        .settle(
            tokens_over,
            Estimate {
                cost_micros: Some(0),
                tokens: 1001,
            },
        )
        .await
        .unwrap();
    assert!(s.overran);
}

#[tokio::test]
async fn reservations_are_validated() {
    let f = Fixture::new().await;
    let e = f
        .gate
        .reserve(ReserveRequest {
            ttl: Duration::zero(),
            ..req(&f, 1.0)
        })
        .await
        .unwrap_err();
    assert!(matches!(e, BudgetError::Invalid(_)), "{e}");
    // A hold cannot outlast the maximum; exactly the maximum is fine.
    let max = Duration::hours(aai_budget::MAX_RESERVATION_TTL_HOURS);
    let e = f
        .gate
        .reserve(ReserveRequest {
            ttl: max + Duration::seconds(1),
            ..req(&f, 1.0)
        })
        .await
        .unwrap_err();
    assert!(e.to_string().contains("at most 24 hours"), "{e}");
    let ok = f
        .gate
        .reserve(ReserveRequest {
            ttl: max,
            ..req(&f, 1.0)
        })
        .await
        .unwrap();
    f.gate
        .settle(
            ok.reservation.unwrap(),
            Estimate::from_usd(Some(0.0), 0).unwrap(),
        )
        .await
        .unwrap();
    let e = f
        .gate
        .reserve(ReserveRequest {
            employee: Some(f.outsider),
            ..req(&f, 1.0)
        })
        .await
        .unwrap_err();
    assert!(matches!(e, BudgetError::Invalid(_)), "{e}");
    assert_eq!(
        f.count("budget_reservations").await,
        1,
        "only the 24-hour hold was made"
    );
}
