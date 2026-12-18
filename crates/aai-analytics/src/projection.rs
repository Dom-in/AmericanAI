//! Projections. A projection is never presented as a measurement: the type
//! carries its method, its inputs and - when there is too little history -
//! the reason it was withheld instead of a number.

use crate::stats::percentile;
use serde::{Deserialize, Serialize};

/// A spend projection needs at least this many complete days in the month...
pub const SPEND_PROJECTION_MIN_COMPLETE_DAYS: usize = 3;
/// ...and at least this many requests with a recorded cost.
pub const SPEND_PROJECTION_MIN_COSTED_REQUESTS: u64 = 20;

/// A completion forecast needs at least this many complete weeks of history...
pub const FORECAST_MIN_WEEKS: usize = 4;
/// ...in which at least this many tasks were completed.
pub const FORECAST_MIN_COMPLETIONS: u64 = 5;

/// An extrapolation from recorded history. `value` is `None` when withheld.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Projection {
    /// Always true. Present so that serialized data can never be mistaken
    /// for a measurement.
    pub is_projection: bool,
    pub value: Option<f64>,
    /// Range from the 25th/75th percentile of the observed rate.
    pub low: Option<f64>,
    /// `None` with a known `value` means the range is unbounded on this side.
    pub high: Option<f64>,
    /// What `value`, `low` and `high` are measured in.
    pub unit: String,
    /// Plain-language description of the computation.
    pub method: String,
    /// Number of complete periods the rate was observed over.
    pub samples: u64,
    /// The inputs were a known subtotal, so the projection understates.
    pub inputs_are_lower_bound: bool,
    /// Why no number is given (states the threshold that was not met).
    pub withheld: Option<String>,
}

impl Projection {
    pub fn withheld(unit: &str, method: &str, samples: u64, reason: impl Into<String>) -> Self {
        Self {
            is_projection: true,
            value: None,
            low: None,
            high: None,
            unit: unit.to_string(),
            method: method.to_string(),
            samples,
            inputs_are_lower_bound: false,
            withheld: Some(reason.into()),
        }
    }
}

pub(crate) const SPEND_METHOD: &str = "linear run-rate: known spend so far this month + (mean known \
     spend per complete day this month x days remaining); range uses the 25th and 75th percentile \
     day instead of the mean";

/// End-of-month spend from this month's history.
///
/// * `complete_days` - known spend of each complete day of the month so far
///   (days without requests are zeros: an idle day is part of the run-rate).
/// * `to_date` - known spend so far, the current partial day included.
/// * `remaining_days` - from now to the end of the month, fractional.
pub fn project_month_spend(
    complete_days: &[f64],
    to_date: f64,
    remaining_days: f64,
    costed_requests: u64,
    inputs_are_lower_bound: bool,
) -> Projection {
    let samples = complete_days.len() as u64;
    if complete_days.len() < SPEND_PROJECTION_MIN_COMPLETE_DAYS
        || costed_requests < SPEND_PROJECTION_MIN_COSTED_REQUESTS
    {
        return Projection::withheld(
            "usd",
            SPEND_METHOD,
            samples,
            format!(
                "not enough data: a projection needs at least {SPEND_PROJECTION_MIN_COMPLETE_DAYS} \
                 complete days this month and {SPEND_PROJECTION_MIN_COSTED_REQUESTS} requests with a \
                 recorded cost; there are {} complete day(s) and {costed_requests} such request(s)",
                complete_days.len()
            ),
        );
    }
    let mut sorted = complete_days.to_vec();
    sorted.sort_by(f64::total_cmp);
    let mean = sorted.iter().sum::<f64>() / sorted.len() as f64;
    let remaining = remaining_days.max(0.0);
    let at = |rate: f64| to_date + rate * remaining;
    Projection {
        is_projection: true,
        value: Some(at(mean)),
        low: percentile(&sorted, 25.0).map(at),
        high: percentile(&sorted, 75.0).map(at),
        unit: "usd".into(),
        method: SPEND_METHOD.into(),
        samples,
        inputs_are_lower_bound,
        withheld: None,
    }
}

pub(crate) const FORECAST_METHOD: &str = "remaining tasks / mean tasks completed per complete week \
     over the observed weeks; range uses the 75th and 25th percentile week; assumes the scope \
     (number of tasks) does not change";

/// Weeks until the remaining tasks are done, from weekly throughput.
///
/// `weekly_completions` holds the completions of each complete week observed,
/// oldest first, zero weeks included.
pub fn forecast_weeks_remaining(weekly_completions: &[u64], remaining_tasks: u64) -> Projection {
    let samples = weekly_completions.len() as u64;
    let total: u64 = weekly_completions.iter().sum();
    if weekly_completions.len() < FORECAST_MIN_WEEKS || total < FORECAST_MIN_COMPLETIONS {
        return Projection::withheld(
            "weeks",
            FORECAST_METHOD,
            samples,
            format!(
                "not enough data: a forecast needs at least {FORECAST_MIN_WEEKS} complete weeks of \
                 history with {FORECAST_MIN_COMPLETIONS} completed tasks; there are {} week(s) with \
                 {total} completion(s)",
                weekly_completions.len()
            ),
        );
    }
    let mut sorted: Vec<f64> = weekly_completions.iter().map(|n| *n as f64).collect();
    sorted.sort_by(f64::total_cmp);
    let mean = sorted.iter().sum::<f64>() / sorted.len() as f64;
    let remaining = remaining_tasks as f64;
    let weeks = |rate: f64| (rate > 0.0).then(|| remaining / rate);
    Projection {
        is_projection: true,
        value: weeks(mean),
        // A fast week (p75) gives the optimistic end of the range.
        low: percentile(&sorted, 75.0).and_then(weeks),
        // If the slow quartile week completed nothing, the slow end is unbounded.
        high: percentile(&sorted, 25.0).and_then(weeks),
        unit: "weeks".into(),
        method: FORECAST_METHOD.into(),
        samples,
        inputs_are_lower_bound: false,
        withheld: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spend_projection_is_withheld_under_either_threshold() {
        let p = project_month_spend(&[1.0, 2.0], 3.0, 10.0, 500, false);
        assert_eq!(p.value, None);
        assert!(
            p.withheld
                .as_deref()
                .is_some_and(|r| r.contains("at least 3 complete days"))
        );
        let p = project_month_spend(&[1.0, 2.0, 3.0], 6.0, 10.0, 19, false);
        assert_eq!(p.value, None);
        assert!(
            p.withheld
                .as_deref()
                .is_some_and(|r| r.contains("19 such request"))
        );
        assert!(p.is_projection);
    }

    #[test]
    fn spend_projection_uses_mean_and_quartile_days() {
        let p = project_month_spend(&[1.0, 2.0, 3.0, 6.0], 12.5, 10.0, 40, true);
        assert_eq!(p.value, Some(12.5 + 3.0 * 10.0));
        assert_eq!(p.low, Some(12.5 + 1.0 * 10.0));
        assert_eq!(p.high, Some(12.5 + 3.0 * 10.0));
        assert!(p.inputs_are_lower_bound);
        assert!(p.withheld.is_none());
        assert!(p.method.contains("linear run-rate"));
    }

    #[test]
    fn forecast_is_withheld_without_history() {
        assert_eq!(forecast_weeks_remaining(&[3, 3, 3], 10).value, None);
        let p = forecast_weeks_remaining(&[1, 1, 1, 1], 10);
        assert_eq!(p.value, None);
        assert!(
            p.withheld
                .as_deref()
                .is_some_and(|r| r.contains("4 week(s) with 4 completion(s)"))
        );
    }

    #[test]
    fn forecast_range_can_be_unbounded() {
        let p = forecast_weeks_remaining(&[0, 0, 4, 4], 8);
        assert_eq!(p.value, Some(4.0));
        assert_eq!(p.low, Some(2.0));
        assert_eq!(p.high, None);
        let p = forecast_weeks_remaining(&[2, 2, 4, 4], 12);
        assert_eq!(p.value, Some(4.0));
        assert_eq!(p.low, Some(3.0));
        assert_eq!(p.high, Some(6.0));
    }
}
