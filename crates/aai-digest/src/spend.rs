//! Spend from recorded usage only. A call without a recorded cost is
//! counted as unpriced; it is never given a price here.

use crate::error::DigestResult;
use crate::model::{Count, Pricing, Spend};
use crate::rows::{capped, count, opt_f64, opt_i64};
use aai_storage::sqlx::sqlite::SqliteRow;

/// Build a [`Spend`] from a row of `TODAY_SPEND` / `TODAY_SPEND_BY_COMPANY`.
/// `cap` is `Some` for the overall row, whose call count can reach the cap.
pub fn from_row(row: &SqliteRow, cap: Option<u32>) -> DigestResult<Spend> {
    let calls = count(row, "calls")?;
    let priced = count(row, "priced")?;
    let calls = match cap {
        Some(cap) => capped(calls, cap),
        None => Count {
            count: calls,
            capped: false,
        },
    };
    Ok(build(
        calls,
        priced,
        count(row, "failed")?,
        opt_f64(row, "cost")?,
        opt_i64(row, "input_tokens")?,
        opt_i64(row, "output_tokens")?,
    ))
}

pub fn build(
    calls: Count,
    priced_calls: u64,
    failed_calls: u64,
    cost: Option<f64>,
    input_tokens: Option<i64>,
    output_tokens: Option<i64>,
) -> Spend {
    let unpriced_calls = calls.count.saturating_sub(priced_calls);
    let pricing = if calls.count == 0 {
        Pricing::NoUsage
    } else if priced_calls == 0 {
        Pricing::Unpriced
    } else if unpriced_calls == 0 {
        Pricing::Priced
    } else {
        Pricing::PartlyPriced
    };
    // SUM over no priced rows is NULL; keep it None rather than $0.00.
    let cost_usd = if priced_calls == 0 { None } else { cost };
    let label = label(pricing, cost_usd, calls, unpriced_calls);
    Spend {
        calls,
        priced_calls,
        unpriced_calls,
        failed_calls,
        cost_usd,
        input_tokens,
        output_tokens,
        pricing,
        label,
    }
}

fn label(pricing: Pricing, cost: Option<f64>, calls: Count, unpriced: u64) -> String {
    let money = cost.map(usd).unwrap_or_default();
    let mut s = match pricing {
        Pricing::NoUsage => return "no usage recorded".to_string(),
        Pricing::Priced => money,
        Pricing::PartlyPriced => format!("{money} + {unpriced} unpriced {}", plural(unpriced)),
        Pricing::Unpriced => format!("unpriced ({} {})", calls.count, plural(calls.count)),
    };
    if calls.capped {
        s.push_str(&format!(" (first {} calls only)", calls.count));
    }
    s
}

fn plural(n: u64) -> &'static str {
    if n == 1 { "call" } else { "calls" }
}

/// Dollars to the cent; a positive amount under a cent is not rounded to
/// zero.
pub fn usd(v: f64) -> String {
    if v > 0.0 && v < 0.005 {
        "under $0.01".to_string()
    } else {
        format!("${v:.2}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn calls(n: u64) -> Count {
        Count {
            count: n,
            capped: false,
        }
    }

    #[test]
    fn no_calls_means_no_usage_not_zero_dollars() {
        let s = build(calls(0), 0, 0, None, None, None);
        assert_eq!(s.pricing, Pricing::NoUsage);
        assert_eq!(s.cost_usd, None);
        assert_eq!(s.label, "no usage recorded");
    }

    #[test]
    fn calls_without_costs_are_unpriced() {
        let s = build(calls(4), 0, 1, None, Some(10), None);
        assert_eq!(s.pricing, Pricing::Unpriced);
        assert_eq!(s.cost_usd, None);
        assert_eq!(s.unpriced_calls, 4);
        assert_eq!(s.label, "unpriced (4 calls)");
    }

    #[test]
    fn partly_priced_names_the_unpriced_calls() {
        let s = build(calls(3), 2, 0, Some(1.234), None, None);
        assert_eq!(s.pricing, Pricing::PartlyPriced);
        assert_eq!(s.label, "$1.23 + 1 unpriced call");
    }

    #[test]
    fn capped_counts_say_so() {
        let c = Count {
            count: 10,
            capped: true,
        };
        let s = build(c, 10, 0, Some(2.0), None, None);
        assert_eq!(s.label, "$2.00 (first 10 calls only)");
    }

    #[test]
    fn tiny_amounts_are_not_shown_as_zero() {
        assert_eq!(usd(0.001), "under $0.01");
        assert_eq!(usd(0.0), "$0.00");
        assert_eq!(usd(12.346), "$12.35");
    }
}
