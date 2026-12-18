//! Progress reporting, cancellation and the injectable clock.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::error::{BackupError, BackupResult};

/// Cooperative cancellation flag. Cloning shares the flag.
///
/// Long operations poll it between files and between blocks of a large file;
/// a cancelled operation returns [`BackupError::Cancelled`] and removes
/// whatever partial output it had produced.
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

    pub(crate) fn check(&self) -> BackupResult<()> {
        if self.is_cancelled() {
            Err(BackupError::Cancelled)
        } else {
            Ok(())
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// Taking the transactionally consistent database snapshot.
    SnapshotDatabase,
    /// Integrity checks and metadata collection on a database copy.
    CheckDatabase,
    /// Listing the files of the data roots.
    ScanFiles,
    /// Writing the archive.
    WriteArchive,
    /// Reading an archive and checking every hash.
    VerifyArchive,
    /// Extracting an archive into the staging area.
    Extract,
    /// Migrating a staged database forward.
    Migrate,
    /// Final durable write (fsync, rename, marker).
    Finalize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    pub phase: Phase,
    pub bytes_done: u64,
    /// `None` when the total is not known in advance (reading an archive).
    pub bytes_total: Option<u64>,
    pub files_done: u64,
    pub files_total: Option<u64>,
    /// Archive-relative path of the file being processed, if any.
    pub current: Option<String>,
}

impl Progress {
    pub(crate) fn phase(phase: Phase) -> Self {
        Self {
            phase,
            bytes_done: 0,
            bytes_total: None,
            files_done: 0,
            files_total: None,
            current: None,
        }
    }
}

/// Receives progress updates. Called from a blocking worker thread, so it must
/// be cheap and must not block (send into a channel, emit a UI event).
pub type ProgressFn = Arc<dyn Fn(Progress) + Send + Sync>;

/// Progress sink plus cancellation flag, passed to every long operation.
#[derive(Clone, Default)]
pub struct Control {
    pub progress: Option<ProgressFn>,
    pub cancel: CancelFlag,
}

impl Control {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_progress(mut self, f: impl Fn(Progress) + Send + Sync + 'static) -> Self {
        self.progress = Some(Arc::new(f));
        self
    }

    pub fn with_cancel(mut self, cancel: CancelFlag) -> Self {
        self.cancel = cancel;
        self
    }

    pub(crate) fn report(&self, p: Progress) {
        if let Some(f) = &self.progress {
            f(p);
        }
    }

    pub(crate) fn check(&self) -> BackupResult<()> {
        self.cancel.check()
    }
}

impl std::fmt::Debug for Control {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Control")
            .field("has_progress", &self.progress.is_some())
            .field("cancel", &self.cancel)
            .finish()
    }
}

/// Source of "now". The scheduling and retention functions take explicit
/// timestamps; the service uses a `Clock` wherever it needs the current time
/// so tests can drive time deterministically.
pub trait Clock: Send + Sync {
    fn now(&self) -> DateTime<Utc>;
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> DateTime<Utc> {
        aai_core::now()
    }
}
