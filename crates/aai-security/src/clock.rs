//! Injected time. Every expiry and lockout decision reads the clock through
//! this trait so tests move time deterministically instead of sleeping.
//!
//! Same shape as `aai_bridge::clock::Clock`; the two should be merged into
//! `aai-core` by the integrator.

use chrono::{DateTime, Duration, Utc};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Instant;

pub trait Clock: Send + Sync {
    fn now(&self) -> DateTime<Utc>;

    /// Time passed since some fixed moment of this process. Unlike
    /// [`Clock::now`] it cannot be set back.
    fn elapsed(&self) -> std::time::Duration;
}

/// Wall clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

static STARTED: LazyLock<Instant> = LazyLock::new(Instant::now);

impl Clock for SystemClock {
    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }

    fn elapsed(&self) -> std::time::Duration {
        STARTED.elapsed()
    }
}

/// A clock that only moves when told to. Clones share the same time.
#[derive(Debug, Clone)]
pub struct ManualClock {
    now: Arc<Mutex<DateTime<Utc>>>,
    elapsed: Arc<Mutex<std::time::Duration>>,
}

impl ManualClock {
    pub fn new(start: DateTime<Utc>) -> Self {
        Self {
            now: Arc::new(Mutex::new(start)),
            elapsed: Arc::default(),
        }
    }

    pub fn advance_secs(&self, secs: u64) {
        let mut now = self.now.lock().unwrap_or_else(PoisonError::into_inner);
        *now = add_secs(*now, secs);
        *self.elapsed.lock().unwrap_or_else(PoisonError::into_inner) +=
            std::time::Duration::from_secs(secs);
    }

    /// Someone set the computer's clock to `to`. No time passes.
    pub fn set_wall(&self, to: DateTime<Utc>) {
        *self.now.lock().unwrap_or_else(PoisonError::into_inner) = to;
    }

    /// The process was restarted: the wall clock stays, elapsed time starts again.
    pub fn restarted(&self) -> Self {
        Self::new(self.now())
    }
}

impl Clock for ManualClock {
    fn now(&self) -> DateTime<Utc> {
        *self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn elapsed(&self) -> std::time::Duration {
        *self.elapsed.lock().unwrap_or_else(PoisonError::into_inner)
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
