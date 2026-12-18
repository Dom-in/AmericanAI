//! Order statistics over recorded samples.

use serde::{Deserialize, Serialize};

/// Summary of a set of observed values (durations in seconds or milliseconds,
/// amounts...). Percentiles use the nearest-rank method, so every reported
/// percentile is a value that was actually observed - nothing is interpolated.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Distribution {
    /// Number of samples; always at least 1 (an empty set has no distribution).
    pub count: u64,
    pub min: f64,
    pub p50: f64,
    pub p90: f64,
    pub p95: f64,
    pub p99: f64,
    pub max: f64,
    pub mean: f64,
    pub sum: f64,
}

/// The `p`-th percentile (0 < p <= 100) of an ascending slice by nearest rank:
/// the smallest value such that at least p% of the samples are <= it.
/// `None` for an empty slice.
pub fn percentile(sorted: &[f64], p: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    let p = p.clamp(0.0, 100.0);
    let rank = (p / 100.0 * sorted.len() as f64).ceil() as usize;
    sorted.get(rank.clamp(1, sorted.len()) - 1).copied()
}

impl Distribution {
    /// `None` when there are no samples. Non-finite samples are dropped.
    pub fn from_samples(samples: impl IntoIterator<Item = f64>) -> Option<Self> {
        let mut v: Vec<f64> = samples.into_iter().filter(|x| x.is_finite()).collect();
        v.sort_by(f64::total_cmp);
        let (first, last) = (*v.first()?, *v.last()?);
        let sum: f64 = v.iter().sum();
        let pct = |p: f64| percentile(&v, p).unwrap_or(last);
        Some(Self {
            count: v.len() as u64,
            min: first,
            p50: pct(50.0),
            p90: pct(90.0),
            p95: pct(95.0),
            p99: pct(99.0),
            max: last,
            mean: sum / v.len() as f64,
            sum,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_has_no_distribution() {
        assert_eq!(Distribution::from_samples(Vec::<f64>::new()), None);
        assert_eq!(percentile(&[], 50.0), None);
    }

    #[test]
    fn nearest_rank_percentiles_of_1_to_100() {
        let d = Distribution::from_samples((1..=100).rev().map(f64::from)).unwrap();
        assert_eq!(
            (d.min, d.p50, d.p90, d.p95, d.p99, d.max),
            (1.0, 50.0, 90.0, 95.0, 99.0, 100.0)
        );
        assert_eq!(d.count, 100);
        assert_eq!(d.mean, 50.5);
    }

    #[test]
    fn percentiles_are_observed_values() {
        let v = [10.0, 20.0, 30.0, 40.0];
        assert_eq!(percentile(&v, 50.0), Some(20.0));
        assert_eq!(percentile(&v, 51.0), Some(30.0));
        assert_eq!(percentile(&v, 75.0), Some(30.0));
        assert_eq!(percentile(&v, 99.0), Some(40.0));
        assert_eq!(percentile(&v, 0.0), Some(10.0));
    }

    #[test]
    fn single_sample() {
        let d = Distribution::from_samples([7.0]).unwrap();
        assert_eq!(
            (d.min, d.p50, d.p99, d.max, d.mean),
            (7.0, 7.0, 7.0, 7.0, 7.0)
        );
    }

    #[test]
    fn non_finite_samples_are_dropped() {
        let d = Distribution::from_samples([1.0, f64::NAN, 3.0, f64::INFINITY]).unwrap();
        assert_eq!(d.count, 2);
        assert_eq!(d.max, 3.0);
    }
}
