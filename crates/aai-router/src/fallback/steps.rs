//! Per-step rules of an externally supplied chain: which failures move the
//! run to the next step, how many attempts a step gets, and its back-off.
//!
//! The caller that sends the request (the employee runtime) asks
//! [`after_failure`] what to do after each failed attempt.

use super::failure::{FailureKind, FailureReport};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Rules for one chain step. Every field is optional; unset fields use
/// [`StepDefaults`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StepRules {
    /// Failure kinds that move the run to the next step. Empty: every kind
    /// except an invalid request. A kind not listed keeps the run on this
    /// step until its attempts run out, then the run waits for the owner.
    pub advance_on: Vec<FailureKind>,
    /// Attempts on this step (the first included) before moving on.
    pub max_attempts: Option<u32>,
    /// First wait between attempts on this step; doubles per attempt.
    pub backoff_ms: Option<u64>,
}

/// Defaults for unset rules. They match the employee runtime's retry
/// settings (two retries, 750 ms doubling, up to 15 s).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StepDefaults {
    pub max_attempts: u32,
    pub backoff: Duration,
    /// Longest wait spent on one step; a longer `retry_after` moves on instead.
    pub max_wait: Duration,
}

impl Default for StepDefaults {
    fn default() -> Self {
        Self {
            max_attempts: 3,
            backoff: Duration::from_millis(750),
            max_wait: Duration::from_secs(15),
        }
    }
}

/// What to do after a failed attempt on a step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum StepAction {
    /// Try the same option again after this wait.
    RetrySame { after_ms: u64 },
    /// Move to the next option (the caller excludes this one and chooses again).
    NextOption,
    /// Stop: another option would not help, or the rules forbid moving on.
    Stop { reason: String },
}

/// Decide the next step after `failure`, the `attempts`-th attempt (1 = first) on this step.
pub fn after_failure(
    rules: &StepRules,
    failure: &FailureReport,
    attempts: u32,
    defaults: &StepDefaults,
) -> StepAction {
    let kind = failure.kind;
    if kind == FailureKind::InvalidRequest {
        return StepAction::Stop {
            reason: format!("the request was rejected: {}", failure.message),
        };
    }
    let may_advance = rules.advance_on.is_empty() || rules.advance_on.contains(&kind);
    let max_attempts = rules.max_attempts.unwrap_or(defaults.max_attempts).max(1);
    // Retrying the same account cannot fix credentials, credit or a missing model.
    let retryable = matches!(
        kind,
        FailureKind::RateLimited | FailureKind::Outage | FailureKind::Network
    );
    let wait = failure.retry_after.unwrap_or_else(|| {
        let base = rules
            .backoff_ms
            .map_or(defaults.backoff, Duration::from_millis);
        base.saturating_mul(2u32.saturating_pow(attempts.saturating_sub(1).min(16)))
            .min(defaults.max_wait)
    });
    // A step the run may not leave waits as long as the provider asks.
    let can_retry =
        retryable && attempts < max_attempts && (wait <= defaults.max_wait || !may_advance);
    if can_retry
        && (!may_advance || failure.retry_after.is_some() || kind != FailureKind::RateLimited)
    {
        return StepAction::RetrySame {
            after_ms: u64::try_from(wait.as_millis()).unwrap_or(u64::MAX),
        };
    }
    if may_advance {
        StepAction::NextOption
    } else {
        StepAction::Stop {
            reason: format!(
                "{kind} on this step and its rules do not allow moving on; waiting for the owner"
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(kind: FailureKind, retry_after: Option<u64>) -> FailureReport {
        FailureReport::new(kind, "x").with_retry_after(retry_after.map(Duration::from_secs))
    }

    #[test]
    fn transient_failures_retry_then_move_on() {
        let d = StepDefaults::default();
        let r = StepRules::default();
        assert_eq!(
            after_failure(&r, &report(FailureKind::Outage, None), 1, &d),
            StepAction::RetrySame { after_ms: 750 }
        );
        assert_eq!(
            after_failure(&r, &report(FailureKind::Network, None), 2, &d),
            StepAction::RetrySame { after_ms: 1500 }
        );
        assert_eq!(
            after_failure(&r, &report(FailureKind::Outage, None), 3, &d),
            StepAction::NextOption
        );
    }

    #[test]
    fn rate_limits_wait_for_a_short_retry_after_and_move_on_otherwise() {
        let d = StepDefaults::default();
        let r = StepRules::default();
        assert_eq!(
            after_failure(&r, &report(FailureKind::RateLimited, Some(3)), 1, &d),
            StepAction::RetrySame { after_ms: 3000 }
        );
        assert_eq!(
            after_failure(&r, &report(FailureKind::RateLimited, Some(120)), 1, &d),
            StepAction::NextOption
        );
        // Without a retry_after, another account is better than guessing.
        assert_eq!(
            after_failure(&r, &report(FailureKind::RateLimited, None), 1, &d),
            StepAction::NextOption
        );
    }

    #[test]
    fn account_and_model_problems_move_on_at_once_and_bad_requests_stop() {
        let d = StepDefaults::default();
        let r = StepRules::default();
        for k in [
            FailureKind::Auth,
            FailureKind::UsageLimit,
            FailureKind::ModelUnavailable,
            FailureKind::ContextTooLong,
        ] {
            assert_eq!(
                after_failure(&r, &report(k, None), 1, &d),
                StepAction::NextOption
            );
        }
        assert!(matches!(
            after_failure(&r, &report(FailureKind::InvalidRequest, None), 1, &d),
            StepAction::Stop { .. }
        ));
    }

    #[test]
    fn step_rules_override_the_defaults() {
        let d = StepDefaults::default();
        let r = StepRules {
            advance_on: vec![FailureKind::UsageLimit],
            max_attempts: Some(2),
            backoff_ms: Some(100),
        };
        // Outage is not a reason to leave this step: retry, then wait for the owner.
        assert_eq!(
            after_failure(&r, &report(FailureKind::Outage, None), 1, &d),
            StepAction::RetrySame { after_ms: 100 }
        );
        assert!(matches!(
            after_failure(&r, &report(FailureKind::Outage, None), 2, &d),
            StepAction::Stop { reason } if reason.contains("waiting for the owner")
        ));
        // A rate limit is also not listed: hold on this step even without retry_after.
        assert_eq!(
            after_failure(&r, &report(FailureKind::RateLimited, None), 1, &d),
            StepAction::RetrySame { after_ms: 100 }
        );
        assert_eq!(
            after_failure(&r, &report(FailureKind::UsageLimit, None), 1, &d),
            StepAction::NextOption
        );
    }
}
