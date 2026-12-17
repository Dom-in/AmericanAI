//! Small value types shared by every module.

use crate::error::{Result, WinTestError};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// A native window handle (`HWND`) as a plain integer, so it can cross threads
/// and be serialised. It is only meaningful on the machine and in the session
/// that produced it, and becomes stale when the window is destroyed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct WindowHandle(pub isize);

/// A rectangle in physical screen pixels (`right`/`bottom` exclusive).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub fn width(&self) -> i32 {
        (self.right - self.left).max(0)
    }

    pub fn height(&self) -> i32 {
        (self.bottom - self.top).max(0)
    }

    pub fn is_empty(&self) -> bool {
        self.width() == 0 || self.height() == 0
    }

    pub fn center(&self) -> (i32, i32) {
        (self.left + self.width() / 2, self.top + self.height() / 2)
    }
}

/// Shared emergency-stop flag. Cloning shares the flag; once raised, every
/// polling loop in the crate returns [`WinTestError::Cancelled`] promptly.
#[derive(Debug, Clone, Default)]
pub struct CancelFlag(Arc<AtomicBool>);

impl CancelFlag {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// A deadline combined with the cancellation flag: the one thing every wait
/// loop needs to consult.
#[derive(Debug, Clone)]
pub(crate) struct Deadline {
    started: Instant,
    at: Instant,
    cancel: CancelFlag,
}

impl Deadline {
    pub fn new(timeout: Duration, cancel: &CancelFlag) -> Self {
        let started = Instant::now();
        Self {
            started,
            at: started + timeout,
            cancel: cancel.clone(),
        }
    }

    /// A deadline that is never cancelled, for the plain public wait helpers.
    pub fn after(timeout: Duration) -> Self {
        Self::new(timeout, &CancelFlag::new())
    }

    /// The same deadline, but no later than `limit`.
    pub fn capped(&self, limit: Instant) -> Self {
        Self {
            started: self.started,
            at: self.at.min(limit),
            cancel: self.cancel.clone(),
        }
    }

    pub fn remaining(&self) -> Duration {
        self.at.saturating_duration_since(Instant::now())
    }

    /// Poll `probe` every `interval` until it yields a value, the deadline
    /// passes or the run is cancelled. The probe always runs at least once.
    pub fn poll<T>(
        &self,
        what: &str,
        interval: Duration,
        mut probe: impl FnMut() -> Result<Option<T>>,
    ) -> Result<T> {
        loop {
            if self.cancel.is_cancelled() {
                return Err(WinTestError::Cancelled);
            }
            if let Some(v) = probe()? {
                return Ok(v);
            }
            let left = self.remaining();
            if left.is_zero() {
                return Err(WinTestError::Timeout {
                    what: what.to_string(),
                    waited_ms: self.started.elapsed().as_millis() as u64,
                });
            }
            std::thread::sleep(interval.min(left));
        }
    }

    /// Sleep for `d`, waking early (with an error) on cancellation or deadline.
    pub fn sleep(&self, d: Duration) -> Result<()> {
        let until = Instant::now() + d;
        let capped = self.capped(until);
        match capped.poll::<()>("sleep", Duration::from_millis(25), || Ok(None)) {
            Err(WinTestError::Timeout { .. }) if Instant::now() >= until => Ok(()),
            Err(e) => Err(e),
            Ok(()) => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_dimensions_never_go_negative() {
        let r = Rect::new(10, 10, 5, 30);
        assert_eq!(r.width(), 0);
        assert_eq!(r.height(), 20);
        assert!(r.is_empty());
        assert_eq!(Rect::new(0, 0, 10, 4).center(), (5, 2));
    }

    #[test]
    fn poll_times_out_and_reports_what_it_waited_for() {
        let d = Deadline::after(Duration::from_millis(40));
        let err = d
            .poll::<()>("the moon", Duration::from_millis(10), || Ok(None))
            .unwrap_err();
        assert!(matches!(err, WinTestError::Timeout { ref what, .. } if what == "the moon"));
    }

    #[test]
    fn poll_stops_immediately_when_cancelled() {
        let cancel = CancelFlag::new();
        cancel.cancel();
        let d = Deadline::new(Duration::from_secs(30), &cancel);
        assert!(matches!(
            d.poll::<()>("x", Duration::from_millis(10), || Ok(None)),
            Err(WinTestError::Cancelled)
        ));
        assert!(matches!(
            d.sleep(Duration::from_secs(30)),
            Err(WinTestError::Cancelled)
        ));
    }

    #[test]
    fn sleep_completes_normally_within_the_deadline() {
        let d = Deadline::after(Duration::from_secs(5));
        let t = Instant::now();
        d.sleep(Duration::from_millis(30)).unwrap();
        assert!(t.elapsed() >= Duration::from_millis(30));
    }
}
