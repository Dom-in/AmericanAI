//! Counts starts that did not finish, in a small file in the data folder.
//!
//! The count goes up before anything that can fail. It goes back to zero once
//! the window has reported that it is showing (`startup_ready`) and the app
//! then ran for [`SETTLE`] or was closed in an orderly way. A start that
//! crashes early, hangs until it is ended, or shows a blank window therefore
//! stays counted. The file is kept outside the database because the database may be
//! what is broken; it holds no user data, and losing it only resets the count.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Failed starts in a row before the recovery window opens.
pub const FAILED_STARTS_LIMIT: u32 = 3;
/// Opens the recovery window on purpose: `americanai.exe --recovery`.
pub const RECOVERY_ARG: &str = "--recovery";
pub const FILE_NAME: &str = "start-state.json";
/// How long the app must keep running after its window showed. Automations and
/// unfinished work begin in this time, so a crash they cause still counts.
pub const SETTLE: Duration = Duration::from_secs(30);
/// Closing the window this soon is a change of mind, not a failed start.
const CLOSED_EARLY: Duration = Duration::from_secs(5);
/// A reason is shown on one screen; longer ones are in the log.
const MAX_REASON_CHARS: usize = 600;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartMode {
    Normal,
    /// The app without automations, unfinished work, background checks and the phone link.
    Safe,
    /// Only the recovery window; the database is not opened.
    Recovery,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Record {
    /// Starts in a row that never reported ready.
    failed: u32,
    /// Why the last one stopped, when it could say so.
    reason: Option<String>,
    /// What the owner chose for the next start, used once.
    next: Option<StartMode>,
    /// The owner asked for the default layout; done once the app has opened.
    reset_layout: bool,
    /// A restore prepared in the recovery window that has no audit entry yet.
    unaudited_restore: Option<String>,
    /// An unfinished restore undone in the recovery window that has no audit entry yet.
    unaudited_undo: Option<String>,
}

pub struct Starts {
    path: PathBuf,
    mode: StartMode,
    ready: AtomicBool,
    record: Mutex<Record>,
    /// When setup finished, i.e. when the window could start to show.
    shown: Mutex<Option<Instant>>,
}

impl Starts {
    /// Read the record, decide how to start and count this start.
    pub fn begin(data_dir: &Path, recovery_asked: bool) -> Self {
        let path = data_dir.join(FILE_NAME);
        let mut record = read(&path);
        let mode = match record.next.take() {
            Some(chosen) => chosen,
            None if recovery_asked || record.failed >= FAILED_STARTS_LIMIT => StartMode::Recovery,
            None => StartMode::Normal,
        };
        if mode != StartMode::Recovery {
            record.failed = record.failed.saturating_add(1);
            record.reason = None;
        }
        let starts = Self {
            path,
            mode,
            ready: AtomicBool::new(false),
            record: Mutex::new(record),
            shown: Mutex::new(None),
        };
        starts.update_logged(|_| {});
        starts
    }

    pub fn mode(&self) -> StartMode {
        self.mode
    }

    pub fn is_safe(&self) -> bool {
        self.mode == StartMode::Safe
    }

    pub fn failed(&self) -> u32 {
        self.lock().failed
    }

    pub fn reason(&self) -> Option<String> {
        self.lock().reason.clone()
    }

    /// This start is about to end with an error the app can name.
    pub fn note_failure(&self, reason: &str) {
        let reason: String = reason.chars().take(MAX_REASON_CHARS).collect();
        self.update_logged(|r| r.reason = Some(reason));
    }

    /// Setup is done and the window can draw.
    pub fn note_shown(&self) {
        *self.shown.lock().unwrap_or_else(|p| p.into_inner()) = Some(Instant::now());
    }

    /// The window is up. [`Self::note_settled`] follows after [`SETTLE`].
    pub fn note_ready(&self) {
        self.ready.store(true, Ordering::SeqCst);
    }

    /// This start worked. After a safe start one more failure is enough to
    /// come back to the recovery window, because a normal start is unproven.
    pub fn note_settled(&self) {
        let failed = match self.mode {
            StartMode::Normal => 0,
            StartMode::Safe => FAILED_STARTS_LIMIT - 1,
            StartMode::Recovery => return,
        };
        self.update_logged(|r| {
            r.failed = failed;
            r.reason = None;
        });
    }

    /// The app is closing in an orderly way.
    pub fn note_exit(&self) {
        let shown = *self.shown.lock().unwrap_or_else(|p| p.into_inner());
        self.note_exit_after(shown.map(|at| at.elapsed()));
    }

    fn note_exit_after(&self, shown_for: Option<Duration>) {
        if self.mode == StartMode::Recovery {
            return;
        }
        if self.ready.load(Ordering::SeqCst) {
            self.note_settled();
        } else if shown_for.is_some_and(|d| d < CLOSED_EARLY) {
            self.update_logged(|r| r.failed = r.failed.saturating_sub(1));
        }
    }

    /// How the next start should go. Used by that start only.
    pub fn choose_next(&self, mode: StartMode) -> std::io::Result<()> {
        self.update(|r| r.next = Some(mode))
    }

    pub fn layout_reset_asked(&self) -> bool {
        self.lock().reset_layout
    }

    pub fn set_layout_reset(&self, asked: bool) -> std::io::Result<()> {
        self.update(|r| r.reset_layout = asked)
    }

    /// The restore prepared in the recovery window whose audit entry is still
    /// to be written: the trail is in the database, which is closed there.
    pub fn unaudited_restore(&self) -> Option<String> {
        self.lock().unaudited_restore.clone()
    }

    pub fn set_unaudited_restore(&self, restore_id: Option<&str>) -> std::io::Result<()> {
        self.update(|r| r.unaudited_restore = restore_id.map(str::to_string))
    }

    /// The unfinished restore undone in the recovery window whose audit entry
    /// is still to be written.
    pub fn unaudited_undo(&self) -> Option<String> {
        self.lock().unaudited_undo.clone()
    }

    pub fn set_unaudited_undo(&self, restore_id: Option<&str>) -> std::io::Result<()> {
        self.update(|r| r.unaudited_undo = restore_id.map(str::to_string))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Record> {
        self.record.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Change the record and save it; on an error neither has changed.
    fn update(&self, change: impl FnOnce(&mut Record)) -> std::io::Result<()> {
        let mut record = self.lock();
        let mut changed = record.clone();
        change(&mut changed);
        write(&self.path, &changed)?;
        *record = changed;
        Ok(())
    }

    /// For bookkeeping that must not stop the app from starting.
    fn update_logged(&self, change: impl FnOnce(&mut Record)) {
        if let Err(e) = self.update(change) {
            tracing::warn!(error = %e, path = %self.path.display(), "the start record could not be saved");
        }
    }
}

fn read(path: &Path) -> Record {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Record::default(),
        Err(e) => {
            tracing::warn!(error = %e, path = %path.display(), "the start record could not be read; counting from zero");
            return Record::default();
        }
    };
    serde_json::from_str(&text).unwrap_or_else(|e| {
        tracing::warn!(error = %e, path = %path.display(), "the start record is damaged; counting from zero");
        Record::default()
    })
}

/// Written beside the file and renamed, so a crash never leaves half a record.
fn write(path: &Path, record: &Record) -> std::io::Result<()> {
    let partial = path.with_extension("json.partial");
    std::fs::write(&partial, serde_json::to_vec_pretty(record)?)?;
    std::fs::rename(&partial, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start(dir: &Path) -> Starts {
        Starts::begin(dir, false)
    }

    #[test]
    fn three_failed_starts_open_the_recovery_window() {
        let dir = tempfile::tempdir().unwrap();
        for _ in 0..FAILED_STARTS_LIMIT {
            assert_eq!(start(dir.path()).mode(), StartMode::Normal);
        }
        let recovery = start(dir.path());
        assert_eq!(recovery.mode(), StartMode::Recovery);
        assert_eq!(recovery.failed(), 3);
        // Opening or closing the recovery window is not another failed start, and it comes back.
        recovery.note_shown();
        recovery.note_exit();
        let again = start(dir.path());
        assert_eq!((again.mode(), again.failed()), (StartMode::Recovery, 3));
    }

    #[test]
    fn a_start_that_settles_clears_the_count() {
        let dir = tempfile::tempdir().unwrap();
        start(dir.path());
        start(dir.path()).note_settled();
        let next = start(dir.path());
        assert_eq!((next.mode(), next.failed()), (StartMode::Normal, 1));
        // So does closing the app in an orderly way once the window was up.
        next.note_ready();
        next.note_exit();
        assert_eq!(start(dir.path()).failed(), 1);
    }

    #[test]
    fn a_crash_soon_after_the_window_showed_is_counted() {
        let dir = tempfile::tempdir().unwrap();
        for _ in 0..FAILED_STARTS_LIMIT {
            start(dir.path()).note_ready();
        }
        assert_eq!(start(dir.path()).mode(), StartMode::Recovery);
    }

    #[test]
    fn the_choice_is_used_once_and_beats_the_count_and_the_argument() {
        let dir = tempfile::tempdir().unwrap();
        for _ in 0..FAILED_STARTS_LIMIT {
            start(dir.path());
        }
        start(dir.path()).choose_next(StartMode::Safe).unwrap();
        // A restart passes the same arguments on.
        assert_eq!(Starts::begin(dir.path(), true).mode(), StartMode::Safe);
        // The safe start never became ready, so the window comes back.
        assert_eq!(start(dir.path()).mode(), StartMode::Recovery);
    }

    #[test]
    fn after_a_safe_start_one_failed_normal_start_is_enough() {
        let dir = tempfile::tempdir().unwrap();
        Starts::begin(dir.path(), true)
            .choose_next(StartMode::Safe)
            .unwrap();
        let safe = start(dir.path());
        assert!(safe.is_safe());
        safe.note_settled();
        assert_eq!(start(dir.path()).mode(), StartMode::Normal);
        assert_eq!(start(dir.path()).mode(), StartMode::Recovery);
    }

    #[test]
    fn closing_early_is_not_a_failure_but_closing_a_blank_window_is() {
        let dir = tempfile::tempdir().unwrap();
        start(dir.path()).note_exit_after(Some(Duration::from_secs(1)));
        assert_eq!(start(dir.path()).failed(), 1);
        start(dir.path()).note_exit_after(Some(Duration::from_secs(60)));
        assert_eq!(start(dir.path()).failed(), 3);
    }

    #[test]
    fn the_reason_belongs_to_the_last_start_only() {
        let dir = tempfile::tempdir().unwrap();
        let first = start(dir.path());
        first.note_failure(&"x".repeat(5000));
        assert_eq!(first.reason().unwrap().len(), MAX_REASON_CHARS);
        assert!(read(&dir.path().join(FILE_NAME)).reason.is_some());
        assert_eq!(start(dir.path()).reason(), None);
    }

    #[test]
    fn a_damaged_record_never_blocks_the_start() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(FILE_NAME), b"{ not json").unwrap();
        let s = start(dir.path());
        assert_eq!((s.mode(), s.failed()), (StartMode::Normal, 1));
    }

    #[test]
    fn a_restore_waits_for_its_audit_entry_over_failed_starts() {
        let dir = tempfile::tempdir().unwrap();
        start(dir.path()).set_unaudited_restore(Some("r1")).unwrap();
        start(dir.path()).note_failure("crashed");
        let next = start(dir.path());
        assert_eq!(next.unaudited_restore().as_deref(), Some("r1"));
        next.set_unaudited_restore(None).unwrap();
        assert_eq!(start(dir.path()).unaudited_restore(), None);
    }

    #[test]
    fn an_undo_waits_for_its_audit_entry_over_failed_starts() {
        let dir = tempfile::tempdir().unwrap();
        start(dir.path()).set_unaudited_undo(Some("r2")).unwrap();
        start(dir.path()).note_failure("crashed");
        let next = start(dir.path());
        assert_eq!(next.unaudited_undo().as_deref(), Some("r2"));
        next.set_unaudited_undo(None).unwrap();
        assert_eq!(start(dir.path()).unaudited_undo(), None);
    }

    #[test]
    fn a_layout_reset_waits_until_it_was_done() {
        let dir = tempfile::tempdir().unwrap();
        Starts::begin(dir.path(), true)
            .set_layout_reset(true)
            .unwrap();
        assert!(start(dir.path()).layout_reset_asked());
        start(dir.path()).set_layout_reset(false).unwrap();
        assert!(!start(dir.path()).layout_reset_asked());
    }
}
