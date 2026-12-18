//! Unit tests of the decision rules.
use super::*;
use crate::model::{Cap, CapId, Scope};
use crate::money::{Limit, Money};
use crate::period::{Period, Span};
use aai_core::id::CompanyId;
use chrono::Duration;

fn reading(limit: Limit, recorded: i64, period: Period) -> CapReading {
    let start = DateTime::parse_from_rfc3339("2026-03-01T00:00:00Z")
        .unwrap()
        .with_timezone(&Utc);
    let days = if period == Period::Daily { 1 } else { 31 };
    CapReading {
        cap_units: limit.units().unwrap(),
        cap: Cap {
            id: CapId::new(),
            scope: Scope::company(CompanyId::new()),
            period,
            limit,
            updated_at: start,
            updated_by: "owner".into(),
        },
        span: Span {
            start,
            end: start + Duration::days(days),
        },
        recorded,
        unknown_requests: 0,
        held: 0,
        held_unpriced: 0,
    }
}

fn dollars(d: i64) -> Limit {
    Limit::Money {
        amount: Money::usd_cents(d * 100).unwrap(),
    }
}

fn est(micros: Option<i64>, tokens: u64) -> Estimate {
    Estimate {
        cost_micros: micros,
        tokens,
    }
}

#[test]
fn thresholds() {
    let ten = 10_000_000;
    let j = judge(
        reading(dollars(10), 0, Period::Monthly),
        &est(Some(0), 0),
        false,
    )
    .unwrap();
    assert_eq!((j.verdict, j.pct), (Verdict::Within, 0));
    let j = judge(
        reading(dollars(10), ten * 79 / 100, Period::Monthly),
        &est(Some(0), 0),
        false,
    )
    .unwrap();
    assert_eq!(j.verdict, Verdict::Within);
    let j = judge(
        reading(dollars(10), ten * 8 / 10, Period::Monthly),
        &est(Some(0), 0),
        false,
    )
    .unwrap();
    assert_eq!((j.verdict, j.pct), (Verdict::Warning, 80));
    let j = judge(
        reading(dollars(10), ten, Period::Monthly),
        &est(Some(0), 0),
        false,
    )
    .unwrap();
    assert_eq!((j.verdict, j.pct), (Verdict::HardStop, 100));
}

#[test]
fn an_estimate_that_would_overshoot_stops() {
    let j = judge(
        reading(dollars(10), 9_000_000, Period::Monthly),
        &est(Some(2_000_000), 0),
        false,
    )
    .unwrap();
    assert_eq!(j.verdict, Verdict::HardStop);
    let msg = reason(&j).message();
    assert!(msg.contains("would exceed"), "{msg}");
    // Landing exactly on the cap is allowed (with a warning).
    let j = judge(
        reading(dollars(10), 9_000_000, Period::Monthly),
        &est(Some(1_000_000), 0),
        false,
    )
    .unwrap();
    assert_eq!((j.verdict, j.pct), (Verdict::Warning, 100));
}

#[test]
fn zero_cap_stops_everything() {
    let j = judge(
        reading(dollars(0), 0, Period::Daily),
        &est(Some(0), 0),
        false,
    )
    .unwrap();
    assert_eq!((j.verdict, j.pct), (Verdict::HardStop, 100));
}

#[test]
fn unpriced_blocks_unless_allowed() {
    let r = reading(dollars(10), 0, Period::Monthly);
    assert_eq!(
        judge(r.clone(), &est(None, 5), false).unwrap().verdict,
        Verdict::Unpriced
    );
    assert_eq!(
        judge(r.clone(), &est(None, 5), true).unwrap().verdict,
        Verdict::Within
    );
    let mut recorded_unpriced = r.clone();
    recorded_unpriced.unknown_requests = 1;
    assert_eq!(
        judge(recorded_unpriced, &est(Some(1), 0), false)
            .unwrap()
            .verdict,
        Verdict::Unpriced
    );
    let mut held_unpriced = r;
    held_unpriced.held_unpriced = 1;
    assert_eq!(
        judge(held_unpriced, &est(Some(1), 0), false)
            .unwrap()
            .verdict,
        Verdict::Unpriced
    );
}

#[test]
fn token_caps_ignore_missing_prices() {
    let r = reading(Limit::Tokens { tokens: 1000 }, 500, Period::Daily);
    let j = judge(r, &est(None, 400), false).unwrap();
    assert_eq!((j.verdict, j.pct), (Verdict::Warning, 90));
}

#[test]
fn owner_is_warned_never_blocked() {
    let j = judge(
        reading(dollars(1), 2_000_000, Period::Monthly),
        &est(Some(0), 0),
        false,
    )
    .unwrap();
    match decide(&[j], Origin::Owner) {
        Outcome::Warn {
            pct,
            owner_exempt,
            open,
        } => {
            assert_eq!(pct, 200);
            assert!(owner_exempt);
            assert!(open.is_empty());
        }
        o => panic!("unexpected {o:?}"),
    }
}

#[test]
fn unattended_block_resumes_at_the_latest_period_end() {
    let daily = judge(
        reading(dollars(1), 1_000_000, Period::Daily),
        &est(Some(0), 0),
        false,
    )
    .unwrap();
    let monthly = judge(
        reading(dollars(5), 5_000_000, Period::Monthly),
        &est(Some(0), 0),
        false,
    )
    .unwrap();
    let month_end = monthly.reading.span.end;
    match decide(&[daily, monthly], Origin::Unattended) {
        Outcome::Block {
            resumes_at,
            open,
            reason,
        } => {
            assert_eq!(resumes_at, Some(month_end));
            assert_eq!(open.len(), 2);
            assert!(matches!(
                reason,
                BlockReason::CapReached {
                    period: Period::Monthly,
                    ..
                }
            ));
        }
        o => panic!("unexpected {o:?}"),
    }
}

#[test]
fn unpriced_block_has_no_resume_time() {
    let hard = judge(
        reading(dollars(1), 1_000_000, Period::Monthly),
        &est(Some(0), 0),
        false,
    )
    .unwrap();
    let unpriced = judge(reading(dollars(5), 0, Period::Daily), &est(None, 0), false).unwrap();
    match decide(&[hard, unpriced], Origin::Unattended) {
        Outcome::Block {
            resumes_at,
            reason,
            open,
        } => {
            assert_eq!(resumes_at, None);
            assert!(matches!(reason, BlockReason::UnpricedUsage { .. }));
            assert_eq!(open[1].1, IncidentKind::Unpriced);
        }
        o => panic!("unexpected {o:?}"),
    }
}

#[test]
fn no_caps_allows() {
    assert_eq!(decide(&[], Origin::Unattended), Outcome::Allow);
    assert_eq!(decide(&[], Origin::Owner), Outcome::Allow);
}
