//! Quiet-run indicator: "no progress for N minutes".
//!
//! Per company, two thresholds turn a run's badge amber and then red when it
//! has reported no progress for that long. Display only: nothing here (or in
//! any caller) may cancel, pause or retry a run because of its level. The
//! thresholds are stored by
//! [`OrgService::quiet_thresholds`](crate::OrgService::quiet_thresholds).

use crate::error::{OrgError, OrgResult};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Largest accepted threshold: one day.
pub const MAX_QUIET_MINUTES: u32 = 1440;

/// Per-company quiet-run thresholds, in minutes without progress.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuietThresholds {
    pub amber_minutes: u32,
    pub red_minutes: u32,
}

impl Default for QuietThresholds {
    fn default() -> Self {
        Self {
            amber_minutes: 5,
            red_minutes: 15,
        }
    }
}

/// How long a run has been quiet, as a badge colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuietLevel {
    Normal,
    Amber,
    Red,
}

impl QuietThresholds {
    /// Require `1 <= amber < red <= MAX_QUIET_MINUTES`.
    pub fn validate(&self) -> OrgResult<()> {
        if self.amber_minutes == 0 {
            return Err(OrgError::Invalid(
                "the amber threshold must be at least 1 minute".into(),
            ));
        }
        if self.red_minutes <= self.amber_minutes {
            return Err(OrgError::Invalid(
                "the red threshold must be longer than the amber threshold".into(),
            ));
        }
        if self.red_minutes > MAX_QUIET_MINUTES {
            return Err(OrgError::Invalid(format!(
                "thresholds must be at most {MAX_QUIET_MINUTES} minutes"
            )));
        }
        Ok(())
    }

    /// Classify a run by the time since its last progress. A threshold is
    /// reached at exactly N minutes. A `last_progress` in the future (clock
    /// skew) counts as fresh progress.
    pub fn classify(&self, last_progress: DateTime<Utc>, now: DateTime<Utc>) -> QuietLevel {
        let quiet = now.signed_duration_since(last_progress);
        let minutes = |m: u32| chrono::Duration::minutes(i64::from(m));
        if quiet >= minutes(self.red_minutes) {
            QuietLevel::Red
        } else if quiet >= minutes(self.amber_minutes) {
            QuietLevel::Amber
        } else {
            QuietLevel::Normal
        }
    }
}

/// [`QuietThresholds::classify`] as a free function.
pub fn classify(
    thresholds: &QuietThresholds,
    last_progress: DateTime<Utc>,
    now: DateTime<Utc>,
) -> QuietLevel {
    thresholds.classify(last_progress, now)
}
