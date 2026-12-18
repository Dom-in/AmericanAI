//! Spend against a user-set monthly limit, with a labelled projection.

use super::usage::{self, Agg};
use crate::error::AnalyticsResult;
use crate::filter::Filter;
use crate::measured::Measured;
use crate::projection::{Projection, project_month_spend};
use crate::range::{Bucket, Range, RangePreset, TimeRange, UtcOffset, seconds_between};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

/// What a budget applies to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BudgetScope {
    /// `provider_accounts.monthly_limit_usd`
    Account { id: String },
    /// `companies.monthly_budget_usd`
    Company { id: String },
}

/// Month-to-date spend against a limit the user entered.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Budget {
    pub scope: BudgetScope,
    /// The calendar month containing "now", in the user's offset.
    pub month: TimeRange,
    /// The user's limit; unknown when none is set.
    pub limit_usd: Measured<f64>,
    /// Recorded spend so far this month (a lower bound if costs are missing).
    pub spend_usd: Measured<f64>,
    /// `spend / limit`. A lower bound whenever the spend is.
    pub fraction_used: Measured<f64>,
    /// `limit - spend`, floored at zero.
    pub remaining_usd: Measured<f64>,
    /// True when the spend is a lower bound: the remaining amount is then at
    /// most this.
    pub remaining_is_upper_bound: bool,
    /// Whether recorded spend has reached the limit. Known `true` as soon as
    /// the known subtotal reaches it; known `false` only when every cost is known.
    pub exceeded: Measured<bool>,
    /// End-of-month spend. A projection, never a measurement.
    pub projection: Projection,
}

/// Pure core: derive a budget view from the month's raw sums.
pub(crate) fn budget_from(
    scope: BudgetScope,
    month: TimeRange,
    limit: Option<f64>,
    total: &Agg,
    days: &[(crate::range::BucketSpan, Agg)],
    now: DateTime<Utc>,
) -> Budget {
    let spend = total.figures().cost_usd;
    let limit_usd = match limit {
        Some(l) => Measured::user_entered(l),
        None => Measured::unknown("no monthly limit has been set"),
    };
    let lower = spend.lower_bound;
    let derived_cov = || spend.coverage.clone();
    let (fraction_used, remaining_usd, exceeded) = match (limit, spend.value) {
        (None, _) => (
            Measured::unknown("no monthly limit has been set"),
            Measured::unknown("no monthly limit has been set"),
            Measured::unknown("no monthly limit has been set"),
        ),
        (Some(_), None) => {
            let why = spend
                .unknown_reason()
                .unwrap_or("spend this month is not known")
                .to_string();
            (
                Measured::unknown_with(why.clone(), derived_cov()),
                Measured::unknown_with(why.clone(), derived_cov()),
                Measured::unknown_with(why, derived_cov()),
            )
        }
        (Some(l), Some(s)) => {
            let mut fraction = if l > 0.0 {
                Measured::computed_with(s / l, derived_cov())
            } else {
                Measured::unknown_with(
                    "the limit is zero, so a fraction is undefined",
                    derived_cov(),
                )
            };
            fraction.lower_bound = lower && fraction.value.is_some();
            let remaining = Measured::computed_with((l - s).max(0.0), derived_cov());
            let exceeded = if s >= l {
                Measured::computed_with(true, derived_cov())
            } else if !lower {
                Measured::computed_with(false, derived_cov())
            } else {
                Measured::unknown_with(
                    "known spend is below the limit, but some requests have no recorded cost, \
                     so the limit may already be exceeded",
                    derived_cov(),
                )
            };
            (fraction, remaining, exceeded)
        }
    };
    let complete: Vec<f64> = days
        .iter()
        .filter(|(b, _)| b.end <= now)
        .map(|(_, a)| a.cost_sum)
        .collect();
    let remaining_days = if month.end > now {
        seconds_between(now, month.end) / 86_400.0
    } else {
        0.0
    };
    let projection = project_month_spend(
        &complete,
        total.cost_sum,
        remaining_days,
        total.cost_known,
        total.cost_missing > 0,
    );
    Budget {
        scope,
        month,
        limit_usd,
        spend_usd: spend,
        fraction_used,
        remaining_usd,
        remaining_is_upper_bound: lower,
        exceeded,
        projection,
    }
}

pub(crate) async fn budget(
    pool: &SqlitePool,
    scope: BudgetScope,
    filter: &Filter,
    limit: Option<f64>,
    now: DateTime<Utc>,
    offset: UtcOffset,
) -> AnalyticsResult<Budget> {
    let month = Range::from(RangePreset::ThisMonth).resolve(now, offset)?;
    let total = usage::totals(pool, filter, &month).await?;
    let days = usage::series_agg(pool, filter, &month, Bucket::Day).await?;
    Ok(budget_from(scope, month, limit, &total, &days, now))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::range::BucketSpan;
    use chrono::Duration;

    fn month() -> (TimeRange, DateTime<Utc>) {
        let start = DateTime::parse_from_rfc3339("2026-03-01T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let end = DateTime::parse_from_rfc3339("2026-04-01T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        (TimeRange::new(start, end, UtcOffset::UTC).unwrap(), start)
    }

    fn days(costs: &[f64], start: DateTime<Utc>) -> Vec<(BucketSpan, Agg)> {
        costs
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let s = start + Duration::days(i as i64);
                (
                    BucketSpan {
                        key: format!("d{i}"),
                        start: s,
                        end: s + Duration::days(1),
                    },
                    Agg {
                        cost_sum: *c,
                        ..Agg::default()
                    },
                )
            })
            .collect()
    }

    fn scope() -> BudgetScope {
        BudgetScope::Account { id: "a".into() }
    }

    #[test]
    fn no_limit_and_no_data_are_unknown() {
        let (m, start) = month();
        let b = budget_from(
            scope(),
            m,
            None,
            &Agg::default(),
            &[],
            start + Duration::days(5),
        );
        assert_eq!(b.limit_usd.value, None);
        assert_eq!(b.spend_usd.value, None);
        assert_eq!(b.fraction_used.value, None);
        assert_eq!(b.exceeded.value, None);
        assert_eq!(b.projection.value, None);
    }

    #[test]
    fn exceeded_is_certain_from_a_lower_bound_but_not_the_reverse() {
        let (m, start) = month();
        let now = start + Duration::days(10);
        let partial = Agg {
            requests: 50,
            successes: 50,
            cost_sum: 120.0,
            cost_known: 40,
            cost_missing: 10,
            ..Agg::default()
        };
        let b = budget_from(scope(), m, Some(100.0), &partial, &[], now);
        assert_eq!(b.exceeded.value, Some(true));
        assert!(b.fraction_used.lower_bound);
        let b = budget_from(scope(), m, Some(500.0), &partial, &[], now);
        assert_eq!(
            b.exceeded.value, None,
            "below the limit with unknown costs is not 'within budget'"
        );
        assert!(b.remaining_is_upper_bound);
        assert_eq!(b.remaining_usd.value, Some(380.0));
        let full = Agg {
            cost_missing: 0,
            cost_known: 50,
            ..partial
        };
        let b = budget_from(scope(), m, Some(500.0), &full, &[], now);
        assert_eq!(b.exceeded.value, Some(false));
        assert!(!b.fraction_used.lower_bound);
    }

    #[test]
    fn projection_is_withheld_early_in_the_month_and_given_later() {
        let (m, start) = month();
        let total = Agg {
            requests: 100,
            successes: 100,
            cost_sum: 20.0,
            cost_known: 100,
            ..Agg::default()
        };
        // Two complete days: withheld.
        let d = days(&[10.0, 10.0, 0.0], start);
        let b = budget_from(
            scope(),
            m,
            Some(100.0),
            &total,
            &d,
            start + Duration::days(2) + Duration::hours(1),
        );
        assert_eq!(b.projection.value, None);
        assert!(b.projection.withheld.is_some());
        // Four complete days at 5/day, 27 days remaining.
        let d = days(&[5.0, 5.0, 5.0, 5.0, 0.0], start);
        let b = budget_from(
            scope(),
            m,
            Some(100.0),
            &total,
            &d,
            start + Duration::days(4),
        );
        assert_eq!(b.projection.value, Some(20.0 + 5.0 * 27.0));
        assert!(b.projection.is_projection);
    }
}
