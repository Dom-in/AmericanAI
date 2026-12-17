//! Injectable time.
//!
//! The router waits between retries and enforces an overall deadline. Both go
//! through these two small traits so tests run instantly and deterministically:
//! [`ManualClock`] implements both, and "sleeping" on it simply advances time.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Source of the current time for routing decisions (cooldowns, deadlines).
pub trait Clock: Send + Sync {
    fn now(&self) -> DateTime<Utc>;
}

/// How the router waits between retries.
#[async_trait]
pub trait Sleeper: Send + Sync {
    async fn sleep(&self, duration: Duration);
}

/// Wall clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> DateTime<Utc> {
        aai_core::now()
    }
}

/// Real, non-blocking sleep on the tokio timer.
#[derive(Debug, Clone, Copy, Default)]
pub struct TokioSleeper;

#[async_trait]
impl Sleeper for TokioSleeper {
    async fn sleep(&self, duration: Duration) {
        tokio::time::sleep(duration).await;
    }
}

/// A clock that only moves when told to. Sleeping on it returns immediately,
/// advances the clock by the requested duration and records the request, so a
/// test can assert on the exact backoff schedule.
#[derive(Debug, Clone)]
pub struct ManualClock {
    inner: Arc<ManualInner>,
}

#[derive(Debug)]
struct ManualInner {
    start: DateTime<Utc>,
    offset_ms: AtomicI64,
    sleeps: Mutex<Vec<Duration>>,
}

impl ManualClock {
    pub fn starting_at(start: DateTime<Utc>) -> Self {
        Self {
            inner: Arc::new(ManualInner {
                start,
                offset_ms: AtomicI64::new(0),
                sleeps: Mutex::new(Vec::new()),
            }),
        }
    }

    /// Starts at the current wall-clock time, so cooldowns persisted by the
    /// gateway (which uses the wall clock) are in this clock's near future.
    pub fn starting_now() -> Self {
        Self::starting_at(aai_core::now())
    }

    pub fn advance(&self, by: Duration) {
        let ms = i64::try_from(by.as_millis()).unwrap_or(i64::MAX);
        self.inner.offset_ms.fetch_add(ms, Ordering::SeqCst);
    }

    /// Every duration the router asked to sleep, in order.
    pub fn sleeps(&self) -> Vec<Duration> {
        self.inner
            .sleeps
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

impl Clock for ManualClock {
    fn now(&self) -> DateTime<Utc> {
        self.inner.start
            + chrono::Duration::milliseconds(self.inner.offset_ms.load(Ordering::SeqCst))
    }
}

#[async_trait]
impl Sleeper for ManualClock {
    async fn sleep(&self, duration: Duration) {
        self.inner
            .sleeps
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(duration);
        self.advance(duration);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn manual_clock_advances_on_sleep_and_records_it() {
        let clock = ManualClock::starting_now();
        let before = clock.now();
        clock.sleep(Duration::from_secs(5)).await;
        clock.advance(Duration::from_secs(1));
        assert_eq!(clock.now() - before, chrono::Duration::seconds(6));
        assert_eq!(clock.sleeps(), vec![Duration::from_secs(5)]);
    }
}
