//! Where toasts and badges go. The desktop app implements
//! [`NotificationSink`] over tauri-plugin-notification; tests use
//! [`MemorySink`].

use crate::badge::BadgeSuggestion;
use crate::error::{NotifyError, NotifyResult};
use crate::format::Toast;
use std::sync::{Mutex, MutexGuard};

/// Shows toasts and sets the taskbar badge. Implementations report every
/// failure; nothing is retried or dropped silently here.
pub trait NotificationSink: Send + Sync {
    fn show(&self, toast: &Toast) -> NotifyResult<()>;
    fn set_badge(&self, badge: &BadgeSuggestion) -> NotifyResult<()>;
}

/// Show every toast, continuing past failures, and return the failures
/// with the toast that caused each so the caller can log them.
pub fn deliver_all<'a>(
    sink: &dyn NotificationSink,
    toasts: &'a [Toast],
) -> Vec<(&'a Toast, NotifyError)> {
    toasts
        .iter()
        .filter_map(|t| sink.show(t).err().map(|e| (t, e)))
        .collect()
}

/// An in-memory sink that records what it was given. It can be told to
/// fail, to exercise error paths.
#[derive(Debug, Default)]
pub struct MemorySink {
    state: Mutex<MemoryState>,
}

#[derive(Debug, Default, Clone)]
pub struct MemoryState {
    pub toasts: Vec<Toast>,
    pub badges: Vec<BadgeSuggestion>,
    /// When set, `show` and `set_badge` fail with this message.
    pub fail_with: Option<String>,
}

impl MemorySink {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn failing(message: impl Into<String>) -> Self {
        Self {
            state: Mutex::new(MemoryState {
                fail_with: Some(message.into()),
                ..Default::default()
            }),
        }
    }

    /// A copy of everything recorded so far.
    pub fn snapshot(&self) -> NotifyResult<MemoryState> {
        Ok(self.lock()?.clone())
    }

    fn lock(&self) -> NotifyResult<MutexGuard<'_, MemoryState>> {
        self.state
            .lock()
            .map_err(|_| NotifyError::Sink("memory sink lock poisoned".into()))
    }
}

impl NotificationSink for MemorySink {
    fn show(&self, toast: &Toast) -> NotifyResult<()> {
        let mut s = self.lock()?;
        if let Some(msg) = &s.fail_with {
            return Err(NotifyError::Sink(msg.clone()));
        }
        s.toasts.push(toast.clone());
        Ok(())
    }

    fn set_badge(&self, badge: &BadgeSuggestion) -> NotifyResult<()> {
        let mut s = self.lock()?;
        if let Some(msg) = &s.fail_with {
            return Err(NotifyError::Sink(msg.clone()));
        }
        s.badges.push(badge.clone());
        Ok(())
    }
}
