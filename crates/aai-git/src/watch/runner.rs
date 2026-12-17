//! Background polling loop.

use super::IssueSink;
use super::watcher::{IssueWatcher, PollOutcome};
use crate::error::GitResult;
use crate::ids::WatchId;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Result of polling every enabled watch once.
#[derive(Debug, Default)]
pub struct TickReport {
    /// The emergency stop was engaged: nothing was polled.
    pub paused: bool,
    pub polls: Vec<(WatchId, GitResult<PollOutcome>)>,
}

/// Polls all enabled watches on an interval with jitter.
///
/// - `emergency_stop`: while the shared flag is set, ticks do nothing (no
///   requests, no new work). Clearing it resumes polling.
/// - cancellation: `run` returns when the `watch` channel carries `true` or
///   its sender is dropped.
///
/// [`tick`](Self::tick) and [`next_delay`](Self::next_delay) are the whole
/// behaviour and are directly testable; `run` only sleeps between ticks.
pub struct WatcherLoop {
    watcher: IssueWatcher,
    sink: Arc<dyn IssueSink>,
    interval: Duration,
    /// Fraction of the interval (0.0..=1.0) the delay may vary by, either way.
    jitter: f64,
    emergency_stop: Arc<AtomicBool>,
}

impl WatcherLoop {
    pub fn new(watcher: IssueWatcher, sink: Arc<dyn IssueSink>, interval: Duration) -> Self {
        Self {
            watcher,
            sink,
            interval,
            jitter: 0.2,
            emergency_stop: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn with_jitter(mut self, fraction: f64) -> Self {
        self.jitter = if fraction.is_finite() {
            fraction.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self
    }

    /// Share the application's emergency-stop flag.
    pub fn with_emergency_stop(mut self, flag: Arc<AtomicBool>) -> Self {
        self.emergency_stop = flag;
        self
    }

    /// Poll every enabled watch once, in creation order. One watch failing
    /// does not stop the others; each result is reported.
    pub async fn tick(&self) -> GitResult<TickReport> {
        if self.emergency_stop.load(Ordering::SeqCst) {
            return Ok(TickReport {
                paused: true,
                polls: Vec::new(),
            });
        }
        let mut report = TickReport::default();
        for watch in self.watcher.watches().list(true).await? {
            // Re-check between watches so an emergency stop takes effect promptly.
            if self.emergency_stop.load(Ordering::SeqCst) {
                report.paused = true;
                break;
            }
            let result = self.watcher.poll(watch.id, self.sink.as_ref()).await;
            if let Err(e) = &result {
                tracing::warn!(watch = %watch.id, error = %e, "issue watch poll failed");
            }
            report.polls.push((watch.id, result));
        }
        Ok(report)
    }

    /// Delay before the next tick: the interval varied by ±`jitter`, chosen by
    /// `entropy` (any number; uniformly distributed inputs give uniform delays).
    /// Jitter keeps many installations from polling a provider in lockstep.
    pub fn next_delay(&self, entropy: u64) -> Duration {
        let unit = (entropy % 10_001) as f64 / 10_000.0; // 0.0..=1.0
        let factor = 1.0 + self.jitter * (2.0 * unit - 1.0);
        self.interval.mul_f64(factor.max(0.0))
    }

    /// Run until cancelled. Errors are logged and reported per tick; the loop keeps going.
    pub async fn run(&self, mut cancel: tokio::sync::watch::Receiver<bool>) {
        loop {
            if *cancel.borrow() {
                return;
            }
            if let Err(e) = self.tick().await {
                tracing::warn!(error = %e, "issue watcher tick failed");
            }
            let entropy = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| u64::from(d.subsec_nanos()))
                .unwrap_or(0);
            tokio::select! {
                _ = tokio::time::sleep(self.next_delay(entropy)) => {}
                changed = cancel.changed() => {
                    // A dropped sender means the owner is gone: stop.
                    if changed.is_err() || *cancel.borrow() {
                        return;
                    }
                }
            }
        }
    }
}
