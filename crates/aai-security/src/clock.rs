//! Injected time. Every expiry and lockout decision reads the clock through
//! this trait so tests move time deterministically instead of sleeping.
//!
//! Same shape as `aai_bridge::clock::Clock`; the two should be merged into
//! `aai-core` by the integrator.

use chrono::{DateTime, Duration, Utc};
use std::sync::{Arc, Mutex, PoisonError};

pub trait Clock: Send + Sync {
    fn now(&self) -> DateTime<Utc>;
}

/// Wall clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }
}

/// A clock that only moves when told to. Clones share the same time.
#[derive(Debug, Clone)]
pub struct ManualClock {
    now: Arc<Mutex<DateTime<Utc>>>,
}

impl ManualClock {
    pub fn new(start: DateTime<Utc>) -> Self {
        Self {
            now: Arc::new(Mutex::new(start)),
        }
    }

    pub fn advance_secs(&self, secs: u64) {
        let mut now = self.now.lock().unwrap_or_else(PoisonError::into_inner);
        *now = add_secs(*now, secs);
    }
}

impl Clock for ManualClock {
    fn now(&self) -> DateTime<Utc> {
        *self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// `t + secs`, saturating instead of overflowing on absurd inputs.
pub(crate) fn add_secs(t: DateTime<Utc>, secs: u64) -> DateTime<Utc> {
    let secs = i64::try_from(secs)
        .unwrap_or(i64::MAX)
        .min(i64::MAX / 1_000_000);
    t.checked_add_signed(Duration::seconds(secs))
        .unwrap_or(DateTime::<Utc>::MAX_UTC)
}

/// Whole seconds from `earlier` to `later`; zero when `later` is not after `earlier`.
pub(crate) fn secs_between(earlier: DateTime<Utc>, later: DateTime<Utc>) -> u64 {
    u64::try_from((later - earlier).num_seconds()).unwrap_or(0)
}
