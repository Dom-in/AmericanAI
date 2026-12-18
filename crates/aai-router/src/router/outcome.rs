//! Small helpers for statistics, budgets and backoff jitter.

use crate::selection::Candidate;
use crate::stats::RequestOutcome;
use aai_gateway::{FailureClass, Usage};
use chrono::{DateTime, Datelike, NaiveDate, Utc};
use std::hash::{BuildHasher, Hasher};
use std::time::Instant;

/// Failures that say something about the model's fitness for the work.
/// Account-level failures (quota, credentials) are tracked by account health
/// instead, and a fatal error is the request's fault, not the model's.
pub(super) fn counts_against_model(class: FailureClass) -> bool {
    matches!(
        class,
        FailureClass::Transient | FailureClass::ModelIncompatible
    )
}

pub(super) fn success_outcome(
    candidate: &Candidate,
    usage: Usage,
    started: Instant,
) -> RequestOutcome {
    RequestOutcome {
        success: true,
        latency_ms: elapsed_ms(started),
        input_tokens: usage.input_tokens,
        output_tokens: usage.output_tokens,
        cost_usd: candidate.pricing.as_ref().and_then(|p| p.cost(usage)),
    }
}

pub(super) fn failure_outcome(started: Instant) -> RequestOutcome {
    RequestOutcome {
        success: false,
        latency_ms: elapsed_ms(started),
        ..Default::default()
    }
}

pub(super) fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// Midnight UTC on the first day of `now`'s month.
pub(super) fn month_start(now: DateTime<Utc>) -> DateTime<Utc> {
    NaiveDate::from_ymd_opt(now.year(), now.month(), 1)
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .map_or(now, |naive| naive.and_utc())
}

/// A pseudo-random number in `0.0..1.0` for backoff jitter. Jitter only needs
/// to de-synchronise retries, so the standard library's randomly seeded hasher
/// is enough and no RNG dependency is pulled in.
pub(crate) fn random_unit() -> f64 {
    let bits = std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish();
    (bits >> 11) as f64 / (1u64 << 53) as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn month_start_is_the_first_at_midnight_utc() {
        let now = DateTime::parse_from_rfc3339("2026-12-17T15:04:05Z")
            .unwrap()
            .with_timezone(&Utc);
        assert_eq!(month_start(now).to_rfc3339(), "2026-12-01T00:00:00+00:00");
    }

    #[test]
    fn jitter_source_stays_in_unit_range_and_varies() {
        let samples: Vec<f64> = (0..64).map(|_| random_unit()).collect();
        assert!(samples.iter().all(|v| (0.0..1.0).contains(v)));
        assert!(
            samples
                .iter()
                .any(|v| (v - samples[0]).abs() > f64::EPSILON)
        );
    }

    #[test]
    fn only_model_related_failures_count_against_a_model() {
        assert!(counts_against_model(FailureClass::Transient));
        assert!(counts_against_model(FailureClass::ModelIncompatible));
        assert!(!counts_against_model(FailureClass::AccountUnavailable));
        assert!(!counts_against_model(FailureClass::Fatal));
    }
}
