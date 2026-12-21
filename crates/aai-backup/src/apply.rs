//! The second half of a restore: swapping staged data into place.
//!
//! [`crate::restore`] prepares a complete, verified, already-migrated
//! replacement next to the live data and records it in a marker file
//! (`restore-pending.json` beside the database). Nothing live is touched until
//! [`apply_staged_at_startup`] runs - which the application must call **before
//! it opens the database**, because a database cannot be replaced while a
//! connection to it exists.
//!
//! The swap is a sequence of renames on the same volume, journalled in the
//! marker:
//!
//! - a crash before the swap starts leaves the live data untouched and the
//!   restore still pending - the next start applies it;
//! - a crash in the middle of the swap is completed (rolled forward) by the
//!   next start: every step is idempotent and the staged data was fully
//!   verified before the marker was written;
//! - a step that *fails* (a file is locked, a hash no longer matches) undoes
//!   the steps already taken, so the previous state is back in place, and
//!   reports [`BackupError::ApplyFailed`].
//!
//! The replaced data is not deleted. It stays in the restore's
//! `.aai-restore/<id>/.../previous` folders until the application calls
//! [`remove_previous_state`].

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::control::Control;
use crate::error::{BackupError, BackupResult};
use crate::fsutil::{
    exists, remove_dir_all_if_exists, remove_file_if_exists, sha256_file, sibling_with_suffix,
    sync_dir, write_atomic,
};
use crate::layout::{absolute, is_within};
use crate::marker_key::{MarkerKey, Signed, SignedMarker};
use crate::paths::INTERNAL_DIR_NAMES;
use crate::secrets::SecretReference;

/// Name of the marker file, in the database's directory.
pub const PENDING_MARKER_NAME: &str = "restore-pending.json";
/// Name of the file recording the last applied restore until the application acknowledges it.
pub const RESULT_FILE_NAME: &str = "restore-result.json";
const MARKER_VERSION: u32 = 1;
/// Files SQLite keeps next to a database. They belong to the database they
/// sit beside and must never be left next to a different one.
pub(crate) const DB_COMPANION_SUFFIXES: [&str; 3] = ["-wal", "-shm", "-journal"];

pub fn pending_marker_path(db_path: &Path) -> PathBuf {
    db_path.with_file_name(PENDING_MARKER_NAME)
}

pub fn result_file_path(db_path: &Path) -> PathBuf {
    db_path.with_file_name(RESULT_FILE_NAME)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PendingState {
    /// Staged and verified; the live data is untouched.
    Staged,
    /// The swap has started. It will be completed on the next start.
    Swapping,
}

/// One thing a restore replaces: the database file or a data root directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwapItem {
    /// `database` or `root:<name>`.
    pub label: String,
    /// The live location.
    pub target: PathBuf,
    /// The verified replacement, on the same volume as `target`.
    pub staged: PathBuf,
    /// Where the current content is moved to.
    pub previous: PathBuf,
    /// Suffixes of companion files that move with `target` (database only).
    #[serde(default)]
    pub companions: Vec<String>,
    /// Whether `target` existed when the swap began (set when it begins).
    #[serde(default)]
    pub original_present: Option<bool>,
}

/// Content of the marker file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingRestore {
    pub version: u32,
    pub restore_id: String,
    pub state: PendingState,
    pub staged_at: DateTime<Utc>,
    pub archive_path: PathBuf,
    pub archive_sha256: String,
    pub backup_id: String,
    pub backup_created_at: DateTime<Utc>,
    /// The automatic backup of the state being replaced.
    pub safety_backup: Option<PathBuf>,
    pub items: Vec<SwapItem>,
    /// The restore's `.aai-restore/<id>` folders (staged and previous data live inside).
    pub staging_dirs: Vec<PathBuf>,
    /// SHA-256 of the staged database, re-checked before and after the swap.
    pub staged_db_sha256: String,
    /// Schema migrations applied to the staged database.
    pub migrated: Vec<i64>,
    /// Secret references in the restored database (see [`AppliedRestore::secret_refs`]).
    #[serde(default)]
    pub secret_refs: Vec<SecretReference>,
}

impl PendingRestore {
    pub(crate) fn new_version() -> u32 {
        MARKER_VERSION
    }
}

/// A restore that has been swapped into place.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedRestore {
    pub restore_id: String,
    pub applied_at: DateTime<Utc>,
    pub archive_path: PathBuf,
    pub archive_sha256: String,
    pub backup_id: String,
    pub backup_created_at: DateTime<Utc>,
    pub safety_backup: Option<PathBuf>,
    /// Labels of what was replaced (`database`, `root:<name>`).
    pub replaced: Vec<String>,
    /// Folders holding the replaced data, until [`remove_previous_state`] is called.
    pub previous_state_dirs: Vec<PathBuf>,
    pub migrated: Vec<i64>,
    /// Secret references in the restored database. The values are not in any
    /// backup: the application should check each against its credential store
    /// and ask the user to re-enter the ones that are missing.
    pub secret_refs: Vec<SecretReference>,
}

// Produced once per process start; boxing the report would only complicate matching on it.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplyOutcome {
    /// No restore was pending; nothing was done.
    NothingPending,
    Applied(AppliedRestore),
    /// The marker is for another restore than the one expected: it was set
    /// aside (`kept_as`) without being acted on.
    SetAside(SetAside),
}

/// What became of a marker that was not for the expected restore.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetAside {
    pub restore_id: String,
    pub kept_as: PathBuf,
    /// The staged copies of the data were removed (else they are still on disk).
    pub staged_data_removed: bool,
}

/// Read the marker, if there is one.
///
/// The marker must carry a valid MAC under `key` (see [`MarkerKey`]); an
/// unsigned, edited or foreign marker is reported as
/// [`BackupError::StagedRestoreUnusable`] and none of its content is trusted.
pub fn read_pending(db_path: &Path, key: &MarkerKey) -> BackupResult<Option<PendingRestore>> {
    let path = pending_marker_path(db_path);
    let bytes = match fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(BackupError::io_at("read", &path, e)),
    };
    let unusable =
        |what: String| BackupError::StagedRestoreUnusable(format!("{} {what}", path.display()));
    let sealed: SignedMarker = serde_json::from_slice(&bytes)
        .map_err(|e| unusable(format!("is not a signed restore marker: {e}")))?;
    let payload = sealed.open(key, Signed::RestoreMarker).ok_or_else(|| {
        unusable(
            "has an invalid signature: it was not written by this installation or was changed"
                .into(),
        )
    })?;
    let marker: PendingRestore = serde_json::from_str(payload)
        .map_err(|e| unusable(format!("is not a valid restore marker: {e}")))?;
    if marker.version != MARKER_VERSION {
        return Err(BackupError::StagedRestoreUnusable(format!(
            "restore marker version {} is not supported",
            marker.version
        )));
    }
    Ok(Some(marker))
}

pub(crate) fn write_pending(
    db_path: &Path,
    key: &MarkerKey,
    marker: &PendingRestore,
) -> BackupResult<()> {
    let sealed = SignedMarker::seal(key, Signed::RestoreMarker, serde_json::to_string(marker)?);
    write_atomic(
        &pending_marker_path(db_path),
        &serde_json::to_vec_pretty(&sealed)?,
    )
}

/// Apply a staged restore, if one is pending.
///
/// # Contract
///
/// Call this at startup **before opening the database** (before
/// `aai_storage::Db::open` / `AppCore::open`), with the same database path.
/// No connection to the database may exist in any process, and nothing may be
/// using the data roots being replaced.
///
/// - `Ok(ApplyOutcome::NothingPending)`: nothing to do; open the database.
/// - `Ok(ApplyOutcome::Applied(_))`: the restored data is in place; open the
///   database, then call `BackupService::acknowledge_restore_result` so the
///   restore is logged, and prompt for the listed secrets.
/// - `Err(BackupError::ApplyFailed { rolled_back: true, .. })`: the swap
///   failed and was undone; the previous data is in place and the pending
///   restore has been dropped (its marker is kept as `restore-failed-<id>.json`
///   for diagnosis). The database may be opened.
/// - `Err(BackupError::ApplyFailed { rolled_back: false, .. })`: the swap
///   failed and could not be undone completely. Do **not** open the database;
///   the marker is still in place and calling this function again continues
///   the swap. The replaced data is intact in the `previous` folders.
/// - `Err(BackupError::StagedRestoreUnusable(_))`: the marker or the staged
///   data is damaged; the live data was not touched. Call
///   [`cancel_staged_restore`] to drop the restore, then open the database.
///
/// `expected` is the restore the application staged last and allows (kept
/// outside the data folder). A marker for any other restore, such as a copy
/// of an old one put back, is set aside unapplied and its staged data is
/// removed ([`ApplyOutcome::SetAside`]); if its swap had begun, the result is
/// [`BackupError::RestoreNotExpected`] and nothing is touched.
pub async fn apply_staged_at_startup(
    db_path: &Path,
    key: &MarkerKey,
    expected: Option<&str>,
) -> BackupResult<ApplyOutcome> {
    let (db_path, key, expected) = (
        db_path.to_path_buf(),
        key.clone(),
        expected.map(str::to_string),
    );
    crate::verify::run_blocking(move || {
        apply_blocking(&db_path, &key, expected.as_deref(), &|_| Ok(()))
    })
    .await
}

/// A swap begun for another restore than the one expected (see
/// [`BackupError::RestoreNotExpected`]): the start stops until it is undone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UnexpectedSwap {
    pub restore_id: String,
    pub staged_at: DateTime<Utc>,
    pub backup_created_at: DateTime<Utc>,
    /// Labels of what it was replacing (`database`, `root:<name>`).
    pub replacing: Vec<String>,
}

/// What [`undo_unexpected_swap`] did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UndoneSwap {
    pub restore_id: String,
    /// The marker, kept for a look.
    pub kept_as: PathBuf,
    /// Where the data the swap had moved in is kept.
    pub kept_data: Vec<PathBuf>,
}

fn unexpected_marker(
    db_path: &Path,
    key: &MarkerKey,
    expected: Option<&str>,
) -> BackupResult<Option<PendingRestore>> {
    let Some(marker) = read_pending(db_path, key)? else {
        return Ok(None);
    };
    validate_marker(db_path, &marker)?;
    Ok(
        (marker.state == PendingState::Swapping && expected != Some(marker.restore_id.as_str()))
            .then_some(marker),
    )
}

/// The swap that stops the start because it is not for the restore expected, if any.
pub fn unexpected_swap(
    db_path: &Path,
    key: &MarkerKey,
    expected: Option<&str>,
) -> BackupResult<Option<UnexpectedSwap>> {
    Ok(
        unexpected_marker(db_path, key, expected)?.map(|m| UnexpectedSwap {
            restore_id: m.restore_id,
            staged_at: m.staged_at,
            backup_created_at: m.backup_created_at,
            replacing: m.items.iter().map(|i| i.label.clone()).collect(),
        }),
    )
}

/// Put back the data that was there before an unexpected swap began
/// (`restore_id`: the one the owner was shown and confirmed). Nothing is
/// deleted: what the swap had moved in goes back to its staging folder, and
/// the marker is kept as `restore-undone-<id>.json`. When everything is back,
/// a signed record of the finished undo is written ([`undone_swap_recorded`]).
pub fn undo_unexpected_swap(
    db_path: &Path,
    key: &MarkerKey,
    expected: Option<&str>,
    restore_id: &str,
) -> BackupResult<UndoneSwap> {
    let marker = unexpected_marker(db_path, key, expected)?
        .filter(|m| m.restore_id == restore_id)
        .ok_or_else(|| {
            BackupError::Invalid(format!(
                "there is no unfinished restore {restore_id} to undo any more"
            ))
        })?;
    if let Err(e) = marker.items.iter().rev().try_for_each(rollback_item) {
        tracing::error!(restore = %restore_id, error = %e, "the unfinished restore could not be undone");
        return Err(BackupError::ApplyFailed {
            step: "undo".into(),
            cause: e.to_string(),
            rolled_back: false,
        });
    }
    let marker_path = pending_marker_path(db_path);
    let kept_as = db_path.with_file_name(format!(
        "restore-undone-{}.json",
        uuid::Uuid::now_v7().simple()
    ));
    fs::rename(&marker_path, &kept_as)
        .map_err(|e| BackupError::io_at("set aside", &marker_path, e))?;
    // Written last: only an undo that got this far has one.
    let record = UndoFinished {
        record: UNDO_FINISHED.into(),
        restore_id: marker.restore_id.clone(),
        finished: true,
        at: aai_core::now(),
    };
    let sealed = SignedMarker::seal(key, Signed::UndoFinished, serde_json::to_string(&record)?);
    write_atomic(
        &db_path.with_file_name(format!(
            "{UNDO_RECORD_PREFIX}{}.json",
            uuid::Uuid::now_v7().simple()
        )),
        &serde_json::to_vec_pretty(&sealed)?,
    )?;
    tracing::warn!(restore = %restore_id, kept_as = %kept_as.display(), "an unfinished restore that was not expected was undone");
    Ok(UndoneSwap {
        restore_id: marker.restore_id,
        kept_as,
        kept_data: marker.staging_dirs,
    })
}

/// What the record of a finished undo says, signed with the marker key in
/// its own domain ([`Signed::UndoFinished`]), so it never verifies as a
/// marker (and a marker never as this), whatever the JSON shapes.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct UndoFinished {
    record: String,
    restore_id: String,
    finished: bool,
    at: DateTime<Utc>,
}

const UNDO_FINISHED: &str = "undo_finished";
const UNDO_RECORD_PREFIX: &str = "restore-undo-finished-";

/// Whether an undo of `restore_id` finished: [`undo_unexpected_swap`] wrote
/// its own signed record at the very end. A copied or renamed marker does
/// not count.
pub fn undone_swap_recorded(db_path: &Path, key: &MarkerKey, restore_id: &str) -> bool {
    let Some(Ok(entries)) = db_path.parent().map(fs::read_dir) else {
        return false;
    };
    entries.flatten().any(|e| {
        let name = e.file_name();
        let name = name.to_string_lossy();
        name.starts_with(UNDO_RECORD_PREFIX)
            && name.ends_with(".json")
            && fs::read(e.path())
                .ok()
                .and_then(|b| serde_json::from_slice::<SignedMarker>(&b).ok())
                .and_then(|s| {
                    s.open(key, Signed::UndoFinished)
                        .and_then(|p| serde_json::from_str::<UndoFinished>(p).ok())
                })
                .is_some_and(|r| {
                    r.record == UNDO_FINISHED && r.finished && r.restore_id == restore_id
                })
    })
}

/// Keep `marker` (already verified, not expected) where it is never acted
/// on, and remove its staged copies of the data. Data a restore replaced
/// (its `previous` folders) is never removed here.
fn set_aside(db_path: &Path, marker: &PendingRestore) -> BackupResult<ApplyOutcome> {
    let marker_path = pending_marker_path(db_path);
    let kept_as = db_path.with_file_name(format!(
        "restore-unexpected-{}.json",
        uuid::Uuid::now_v7().simple()
    ));
    fs::rename(&marker_path, &kept_as)
        .map_err(|e| BackupError::io_at("set aside", &marker_path, e))?;
    tracing::error!(restore = %marker.restore_id, kept_as = %kept_as.display(), "a restore marker that was not staged last was set aside");
    let mut staged_data_removed = true;
    for item in &marker.items {
        let removed = if item.staged.is_dir() {
            remove_dir_all_if_exists(&item.staged)
        } else {
            remove_file_if_exists(&item.staged)
        };
        if let Err(e) = removed {
            tracing::warn!(path = %item.staged.display(), error = %e, "the staged data of a set-aside restore could not be removed");
            staged_data_removed = false;
        }
    }
    for dir in &marker.staging_dirs {
        if !marker
            .items
            .iter()
            .any(|i| i.previous.starts_with(dir) && exists(&i.previous))
            && let Err(e) = remove_restore_dir(dir)
        {
            tracing::warn!(path = %dir.display(), error = %e, "the staging folder of a set-aside restore could not be removed");
        }
    }
    Ok(ApplyOutcome::SetAside(SetAside {
        restore_id: marker.restore_id.clone(),
        kept_as,
        staged_data_removed,
    }))
}

/// `hook` is called with a step name before every state-changing step; tests
/// use it to inject failures and simulated crashes.
pub(crate) fn apply_blocking(
    db_path: &Path,
    key: &MarkerKey,
    expected: Option<&str>,
    hook: &dyn Fn(&str) -> io::Result<()>,
) -> BackupResult<ApplyOutcome> {
    let Some(mut marker) = read_pending(db_path, key)? else {
        return Ok(ApplyOutcome::NothingPending);
    };
    validate_marker(db_path, &marker)?;
    // Checked on the very marker that is acted on below.
    if expected != Some(marker.restore_id.as_str()) {
        if marker.state != PendingState::Staged {
            return Err(BackupError::RestoreNotExpected(format!(
                "restore {} is marked as being swapped in",
                marker.restore_id
            )));
        }
        return set_aside(db_path, &marker);
    }

    if marker.state == PendingState::Staged {
        // Nothing has been touched yet: check the staged data once more, then commit to the swap.
        for item in &marker.items {
            if !exists(&item.staged) {
                return Err(BackupError::StagedRestoreUnusable(format!(
                    "staged data for {} is missing",
                    item.label
                )));
            }
            if exists(&item.previous) {
                return Err(BackupError::StagedRestoreUnusable(format!(
                    "{} already exists",
                    item.previous.display()
                )));
            }
        }
        let db_item = database_item(&marker)?;
        let (hash, _) = sha256_file(&db_item.staged, &Control::new())?;
        if hash != marker.staged_db_sha256 {
            return Err(BackupError::StagedRestoreUnusable(
                "the staged database changed after it was verified".into(),
            ));
        }
        for item in &mut marker.items {
            item.original_present = Some(exists(&item.target));
        }
        marker.state = PendingState::Swapping;
        hook("commit").map_err(|e| BackupError::io("begin restore", e))?;
        write_pending(db_path, key, &marker)?;
    }

    // Swap (or continue an interrupted swap).
    let mut failure: Option<(String, String)> = None;
    for item in &marker.items {
        if let Err(e) = swap_item(item, hook) {
            failure = Some((format!("replacing {}", item.label), e.to_string()));
            break;
        }
    }
    if failure.is_none() {
        let db_item = database_item(&marker)?;
        match sha256_file(&db_item.target, &Control::new()) {
            Ok((hash, _)) if hash == marker.staged_db_sha256 => {}
            Ok(_) => {
                failure = Some((
                    "checking the restored database".into(),
                    "its content differs from the verified staged copy".into(),
                ))
            }
            Err(e) => failure = Some(("checking the restored database".into(), e.to_string())),
        }
    }
    if failure.is_none()
        && let Err(e) = hook("finalize")
    {
        failure = Some(("finalizing".into(), e.to_string()));
    }

    if let Some((step, cause)) = failure {
        let rollback = marker.items.iter().rev().try_for_each(rollback_item);
        return match rollback {
            Ok(()) => {
                let failed =
                    db_path.with_file_name(format!("restore-failed-{}.json", marker.restore_id));
                let record = serde_json::json!({ "marker": marker, "failed_step": step, "cause": cause, "failed_at": aai_core::now() });
                write_atomic(&failed, &serde_json::to_vec_pretty(&record)?)?;
                let marker_path = pending_marker_path(db_path);
                remove_file_if_exists(&marker_path)
                    .map_err(|e| BackupError::io_at("remove", &marker_path, e))?;
                for dir in &marker.staging_dirs {
                    if let Err(e) = remove_restore_dir(dir) {
                        tracing::warn!(path = %dir.display(), error = %e, "could not remove staged restore data");
                    }
                }
                tracing::error!(restore_id = %marker.restore_id, %step, %cause, "restore failed; previous state put back");
                Err(BackupError::ApplyFailed {
                    step,
                    cause,
                    rolled_back: true,
                })
            }
            Err(e) => {
                tracing::error!(restore_id = %marker.restore_id, %step, %cause, rollback_error = %e, "restore failed and could not be undone");
                Err(BackupError::ApplyFailed {
                    step,
                    cause: format!("{cause}; undoing it also failed: {e}"),
                    rolled_back: false,
                })
            }
        };
    }

    let applied = AppliedRestore {
        restore_id: marker.restore_id.clone(),
        applied_at: aai_core::now(),
        archive_path: marker.archive_path.clone(),
        archive_sha256: marker.archive_sha256.clone(),
        backup_id: marker.backup_id.clone(),
        backup_created_at: marker.backup_created_at,
        safety_backup: marker.safety_backup.clone(),
        replaced: marker.items.iter().map(|i| i.label.clone()).collect(),
        previous_state_dirs: marker.staging_dirs.clone(),
        migrated: marker.migrated.clone(),
        secret_refs: marker.secret_refs.clone(),
    };
    // The result is written before the marker is removed: a crash between the
    // two repeats this (idempotent) tail on the next start instead of losing
    // the record that a restore happened.
    write_atomic(
        &result_file_path(db_path),
        &serde_json::to_vec_pretty(&applied)?,
    )?;
    let marker_path = pending_marker_path(db_path);
    remove_file_if_exists(&marker_path)
        .map_err(|e| BackupError::io_at("remove", &marker_path, e))?;
    tracing::info!(restore_id = %applied.restore_id, backup_id = %applied.backup_id, "restore applied");
    Ok(ApplyOutcome::Applied(applied))
}

fn database_item(marker: &PendingRestore) -> BackupResult<&SwapItem> {
    marker
        .items
        .iter()
        .find(|i| i.label == "database")
        .ok_or_else(|| {
            BackupError::StagedRestoreUnusable("the restore marker lists no database".into())
        })
}

/// Refuse markers that do not describe a restore of *this* database, or whose
/// paths could make the swap touch anything but its own targets.
fn validate_marker(db_path: &Path, marker: &PendingRestore) -> BackupResult<()> {
    let unusable = |m: String| Err(BackupError::StagedRestoreUnusable(m));
    let db_item = database_item(marker)?;
    let (expected, recorded) = (absolute(db_path)?, absolute(&db_item.target)?);
    if !(is_within(&expected, &recorded) && is_within(&recorded, &expected)) {
        return unusable(format!(
            "the restore marker is for {}, not {}",
            db_item.target.display(),
            db_path.display()
        ));
    }
    for item in &marker.items {
        let inside_staging = |p: &Path| {
            marker
                .staging_dirs
                .iter()
                .any(|d| is_restore_dir(d) && is_within(p, d) && p != d.as_path())
        };
        if !inside_staging(&item.staged) || !inside_staging(&item.previous) {
            return unusable(format!(
                "{} has staging paths outside the restore's own folders",
                item.label
            ));
        }
        if !item.target.is_absolute() || item.target.parent().is_none() {
            return unusable(format!("{} has an invalid target", item.label));
        }
        if item
            .companions
            .iter()
            .any(|c| !DB_COMPANION_SUFFIXES.contains(&c.as_str()))
        {
            return unusable(format!("{} lists unknown companion files", item.label));
        }
        if marker.state == PendingState::Swapping && item.original_present.is_none() {
            return unusable(format!(
                "{} has no record of its original state",
                item.label
            ));
        }
    }
    Ok(())
}

/// `true` for `<anything>/.aai-restore/<id>`.
fn is_restore_dir(dir: &Path) -> bool {
    dir.is_absolute()
        && dir.file_name().is_some()
        && dir
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            == Some(INTERNAL_DIR_NAMES[0])
}

fn rename(
    from: &Path,
    to: &Path,
    step: &str,
    hook: &dyn Fn(&str) -> io::Result<()>,
) -> io::Result<()> {
    hook(step)?;
    if exists(to) {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{} already exists", to.display()),
        ));
    }
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::rename(from, to)?;
    if let Some(parent) = to.parent() {
        sync_dir(parent)?;
    }
    Ok(())
}

/// Move the current content out and the staged content in. Safe to repeat
/// after an interruption at any point.
fn swap_item(item: &SwapItem, hook: &dyn Fn(&str) -> io::Result<()>) -> io::Result<()> {
    let original_present = item.original_present.unwrap_or(false);
    if !exists(&item.staged) {
        // The staged content has already been moved into place.
        return if exists(&item.target) {
            Ok(())
        } else {
            Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!(
                    "neither {} nor its staged replacement exists",
                    item.target.display()
                ),
            ))
        };
    }
    if exists(&item.target) {
        if !original_present || exists(&item.previous) {
            // Something recreated the target after the swap began - most
            // likely the application opened the database without applying
            // the restore first.
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!(
                    "{} appeared while the restore was pending",
                    item.target.display()
                ),
            ));
        }
        rename(
            &item.target,
            &item.previous,
            &format!("move-out:{}", item.label),
            hook,
        )?;
    }
    for suffix in &item.companions {
        let live = sibling_with_suffix(&item.target, suffix);
        if exists(&live) {
            rename(
                &live,
                &sibling_with_suffix(&item.previous, suffix),
                &format!("move-out:{}{suffix}", item.label),
                hook,
            )?;
        }
    }
    rename(
        &item.staged,
        &item.target,
        &format!("move-in:{}", item.label),
        hook,
    )
}

/// Undo [`swap_item`]: staged content back to staging, previous content back in place.
fn rollback_item(item: &SwapItem) -> io::Result<()> {
    let no_hook = |_: &str| Ok(());
    let original_present = item.original_present.unwrap_or(false);
    let moved_in = !exists(&item.staged)
        && exists(&item.target)
        && (!original_present || exists(&item.previous));
    if moved_in {
        rename(&item.target, &item.staged, "rollback", &no_hook)?;
    }
    if exists(&item.previous) {
        if exists(&item.target) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!(
                    "cannot put back {}: something else is there",
                    item.target.display()
                ),
            ));
        }
        rename(&item.previous, &item.target, "rollback", &no_hook)?;
    }
    for suffix in &item.companions {
        let saved = sibling_with_suffix(&item.previous, suffix);
        if exists(&saved) {
            rename(
                &saved,
                &sibling_with_suffix(&item.target, suffix),
                "rollback",
                &no_hook,
            )?;
        }
    }
    Ok(())
}

/// Remove one of a restore's own `.aai-restore/<id>` folders, and the
/// `.aai-restore` folder itself once it is empty. Refuses any other path.
pub(crate) fn remove_restore_dir(dir: &Path) -> BackupResult<()> {
    if !is_restore_dir(dir) {
        return Err(BackupError::Invalid(format!(
            "{} is not a restore staging folder",
            dir.display()
        )));
    }
    remove_dir_all_if_exists(dir).map_err(|e| BackupError::io_at("remove", dir, e))?;
    if let Some(parent) = dir.parent() {
        match fs::remove_dir(parent) {
            Ok(()) => {}
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::DirectoryNotEmpty
                ) => {}
            Err(e) => {
                tracing::debug!(path = %parent.display(), error = %e, "staging parent not removed")
            }
        }
    }
    Ok(())
}

/// Drop a staged restore that has not started swapping: removes the staged
/// data and the marker. The live data is untouched. Fails with
/// [`BackupError::ApplyFailed`] if the swap has already begun (it must then
/// be completed with [`apply_staged_at_startup`]).
pub fn cancel_staged_restore(db_path: &Path, key: &MarkerKey) -> BackupResult<()> {
    let marker_path = pending_marker_path(db_path);
    let marker = match read_pending(db_path, key) {
        Ok(Some(m)) => m,
        Ok(None) => return Err(BackupError::NoPendingRestore),
        Err(BackupError::StagedRestoreUnusable(reason)) => {
            // An unreadable marker cannot have started a swap this code would
            // recognise; set it aside rather than deleting evidence.
            let aside = db_path.with_file_name(format!(
                "restore-unreadable-{}.json",
                uuid::Uuid::now_v7().simple()
            ));
            fs::rename(&marker_path, &aside)
                .map_err(|e| BackupError::io_at("set aside", &marker_path, e))?;
            tracing::warn!(%reason, kept_as = %aside.display(), "unreadable restore marker set aside");
            return Ok(());
        }
        Err(e) => return Err(e),
    };
    if marker.state != PendingState::Staged {
        return Err(BackupError::ApplyFailed {
            step: "cancel".into(),
            cause: "the swap has already started and must be completed".into(),
            rolled_back: false,
        });
    }
    remove_file_if_exists(&marker_path)
        .map_err(|e| BackupError::io_at("remove", &marker_path, e))?;
    for dir in &marker.staging_dirs {
        if is_restore_dir(dir) {
            remove_restore_dir(dir)?;
        }
    }
    Ok(())
}

/// Delete the data a restore replaced (its `previous` folders). Call this
/// once the user is satisfied with the restored state; until then the old
/// database and data roots remain on disk.
pub fn remove_previous_state(applied: &AppliedRestore) -> BackupResult<()> {
    for dir in &applied.previous_state_dirs {
        remove_restore_dir(dir)?;
    }
    Ok(())
}

/// Whether `data_dir` still holds data a restore replaced (or one staged).
/// When that cannot be read, the answer is yes.
pub fn holds_replaced_data(data_dir: &Path) -> bool {
    fs::exists(data_dir.join(INTERNAL_DIR_NAMES[0])).unwrap_or(true)
}

/// The last applied restore that has not been acknowledged yet.
pub fn read_restore_result(db_path: &Path) -> BackupResult<Option<AppliedRestore>> {
    let path = result_file_path(db_path);
    match fs::read(&path) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(BackupError::io_at("read", &path, e)),
    }
}

pub(crate) fn clear_restore_result(db_path: &Path) -> BackupResult<()> {
    let path = result_file_path(db_path);
    remove_file_if_exists(&path).map_err(|e| BackupError::io_at("remove", &path, e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsutil::sha256_hex;
    use std::cell::Cell;

    fn key() -> MarkerKey {
        MarkerKey::derive(b"test restore marker secret").unwrap()
    }

    /// A staged restore built by hand: a "database" file with companions and
    /// one data root, both with current content, plus the marker.
    struct Fixture {
        _dir: tempfile::TempDir,
        db: PathBuf,
        root: PathBuf,
        marker: PendingRestore,
    }

    const OLD_DB: &[u8] = b"old database";
    const NEW_DB: &[u8] = b"new database (restored)";

    fn fixture(with_current: bool) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let base = std::path::absolute(dir.path()).unwrap();
        let db = base.join("americanai.db");
        let root = base.join("workspaces");
        if with_current {
            fs::write(&db, OLD_DB).unwrap();
            fs::write(sibling_with_suffix(&db, "-wal"), b"old wal").unwrap();
            fs::write(sibling_with_suffix(&db, "-shm"), b"old shm").unwrap();
            fs::create_dir_all(root.join("proj")).unwrap();
            fs::write(root.join("proj/file.txt"), b"old file").unwrap();
            fs::write(root.join("only-in-old.txt"), b"old only").unwrap();
        }
        let staging = base.join(INTERNAL_DIR_NAMES[0]).join("r1");
        let staged_db = staging.join("db/staged/americanai.db");
        fs::create_dir_all(staged_db.parent().unwrap()).unwrap();
        fs::write(&staged_db, NEW_DB).unwrap();
        let staged_root = staging.join("root-workspaces/staged");
        fs::create_dir_all(staged_root.join("proj")).unwrap();
        fs::write(staged_root.join("proj/file.txt"), b"new file").unwrap();

        let marker = PendingRestore {
            version: MARKER_VERSION,
            restore_id: "r1".into(),
            state: PendingState::Staged,
            staged_at: aai_core::now(),
            archive_path: base.join("backup.aaibak"),
            archive_sha256: "0".repeat(64),
            backup_id: "b1".into(),
            backup_created_at: aai_core::now(),
            safety_backup: None,
            items: vec![
                SwapItem {
                    label: "database".into(),
                    target: db.clone(),
                    staged: staged_db,
                    previous: staging.join("db/previous/americanai.db"),
                    companions: DB_COMPANION_SUFFIXES
                        .iter()
                        .map(|s| s.to_string())
                        .collect(),
                    original_present: None,
                },
                SwapItem {
                    label: "root:workspaces".into(),
                    target: root.clone(),
                    staged: staged_root,
                    previous: staging.join("root-workspaces/previous"),
                    companions: vec![],
                    original_present: None,
                },
            ],
            staging_dirs: vec![staging],
            staged_db_sha256: sha256_hex(NEW_DB),
            migrated: vec![],
            secret_refs: vec![],
        };
        write_pending(&db, &key(), &marker).unwrap();
        Fixture {
            _dir: dir,
            db,
            root,
            marker,
        }
    }

    fn assert_old_state(f: &Fixture) {
        assert_eq!(fs::read(&f.db).unwrap(), OLD_DB);
        assert_eq!(
            fs::read(sibling_with_suffix(&f.db, "-wal")).unwrap(),
            b"old wal"
        );
        assert_eq!(
            fs::read(sibling_with_suffix(&f.db, "-shm")).unwrap(),
            b"old shm"
        );
        assert_eq!(fs::read(f.root.join("proj/file.txt")).unwrap(), b"old file");
        assert_eq!(
            fs::read(f.root.join("only-in-old.txt")).unwrap(),
            b"old only"
        );
    }

    fn assert_new_state(f: &Fixture) {
        assert_eq!(fs::read(&f.db).unwrap(), NEW_DB);
        assert!(
            !exists(&sibling_with_suffix(&f.db, "-wal")),
            "a stale WAL must never sit beside the restored database"
        );
        assert!(!exists(&sibling_with_suffix(&f.db, "-shm")));
        assert_eq!(fs::read(f.root.join("proj/file.txt")).unwrap(), b"new file");
        assert!(
            !exists(&f.root.join("only-in-old.txt")),
            "a root is replaced as a whole"
        );
    }

    fn no_hook(_: &str) -> io::Result<()> {
        Ok(())
    }

    #[test]
    fn nothing_pending_is_a_no_op() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("americanai.db");
        fs::write(&db, OLD_DB).unwrap();
        assert_eq!(
            apply_blocking(&db, &key(), None, &no_hook).unwrap(),
            ApplyOutcome::NothingPending
        );
        assert_eq!(fs::read(&db).unwrap(), OLD_DB);
        assert!(matches!(
            cancel_staged_restore(&db, &key()),
            Err(BackupError::NoPendingRestore)
        ));
    }

    #[test]
    fn apply_swaps_everything_and_keeps_the_previous_state() {
        let f = fixture(true);
        let ApplyOutcome::Applied(applied) =
            apply_blocking(&f.db, &key(), Some("r1"), &no_hook).unwrap()
        else {
            panic!("expected a restore")
        };
        assert_new_state(&f);
        assert_eq!(applied.replaced, vec!["database", "root:workspaces"]);
        assert!(!exists(&pending_marker_path(&f.db)));
        assert_eq!(read_restore_result(&f.db).unwrap().unwrap(), applied);

        // The replaced data is still there, companions included, until explicitly removed.
        let previous_db = &f.marker.items[0].previous;
        assert_eq!(fs::read(previous_db).unwrap(), OLD_DB);
        assert_eq!(
            fs::read(sibling_with_suffix(previous_db, "-wal")).unwrap(),
            b"old wal"
        );
        assert_eq!(
            fs::read(f.marker.items[1].previous.join("only-in-old.txt")).unwrap(),
            b"old only"
        );
        remove_previous_state(&applied).unwrap();
        assert!(!exists(&f.marker.staging_dirs[0]));
        assert!(
            !exists(f.marker.staging_dirs[0].parent().unwrap()),
            "the empty .aai-restore folder is removed too"
        );
        assert_new_state(&f);

        // Applying again finds nothing to do.
        assert_eq!(
            apply_blocking(&f.db, &key(), Some("r1"), &no_hook).unwrap(),
            ApplyOutcome::NothingPending
        );
    }

    #[test]
    fn apply_into_an_empty_location_works() {
        let f = fixture(false);
        assert!(matches!(
            apply_blocking(&f.db, &key(), Some("r1"), &no_hook).unwrap(),
            ApplyOutcome::Applied(_)
        ));
        assert_new_state(&f);
    }

    /// Every step at which the process could die during the swap.
    const STEPS: [&str; 8] = [
        "commit",
        "move-out:database",
        "move-out:database-wal",
        "move-out:database-shm",
        "move-in:database",
        "move-out:root:workspaces",
        "move-in:root:workspaces",
        "finalize",
    ];

    #[test]
    fn a_crash_at_any_step_is_completed_by_the_next_start() {
        for step in STEPS {
            let f = fixture(true);
            // A crash: the process stops at `step`; nothing after it runs, nothing is undone.
            let crashed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                apply_blocking(&f.db, &key(), Some("r1"), &|s| {
                    if s == step {
                        panic!("simulated crash at {s}")
                    } else {
                        Ok(())
                    }
                })
            }));
            assert!(crashed.is_err(), "the hook for {step} must have fired");
            if step == "commit" {
                // The swap had not begun: the old state is fully intact.
                assert_old_state(&f);
                assert_eq!(
                    read_pending(&f.db, &key()).unwrap().unwrap().state,
                    PendingState::Staged
                );
            } else {
                assert_eq!(
                    read_pending(&f.db, &key()).unwrap().unwrap().state,
                    PendingState::Swapping,
                    "{step}"
                );
            }
            // Next start.
            let outcome = apply_blocking(&f.db, &key(), Some("r1"), &no_hook).unwrap();
            assert!(matches!(outcome, ApplyOutcome::Applied(_)), "{step}");
            assert_new_state(&f);
            assert!(!exists(&pending_marker_path(&f.db)));
            assert_eq!(
                fs::read(&f.marker.items[0].previous).unwrap(),
                OLD_DB,
                "{step}: the replaced database is preserved"
            );
        }
    }

    #[test]
    fn a_failure_at_any_step_puts_the_previous_state_back() {
        for step in STEPS {
            let f = fixture(true);
            let result = apply_blocking(&f.db, &key(), Some("r1"), &|s| {
                if s == step {
                    Err(io::Error::other("injected failure"))
                } else {
                    Ok(())
                }
            });
            if step == "commit" {
                // Failing before the swap begins is a plain error; the restore stays pending.
                assert!(
                    matches!(result, Err(BackupError::Io { .. })),
                    "{step}: {result:?}"
                );
                assert_old_state(&f);
                assert!(exists(&pending_marker_path(&f.db)));
                continue;
            }
            match result {
                Err(BackupError::ApplyFailed {
                    rolled_back: true,
                    cause,
                    ..
                }) => assert!(cause.contains("injected failure"), "{cause}"),
                other => panic!("{step}: expected a rolled-back failure, got {other:?}"),
            }
            assert_old_state(&f);
            assert!(
                !exists(&pending_marker_path(&f.db)),
                "{step}: a failed restore is not retried on every start"
            );
            assert!(
                exists(&f.db.with_file_name("restore-failed-r1.json")),
                "{step}"
            );
            assert!(
                !exists(&f.marker.staging_dirs[0]),
                "{step}: staged data is cleaned up"
            );
            assert_eq!(read_restore_result(&f.db).unwrap(), None);
            assert_eq!(
                apply_blocking(&f.db, &key(), Some("r1"), &no_hook).unwrap(),
                ApplyOutcome::NothingPending
            );
        }
    }

    #[test]
    fn a_failure_while_restoring_into_an_empty_location_removes_what_was_moved_in() {
        let f = fixture(false);
        let result = apply_blocking(&f.db, &key(), Some("r1"), &|s| {
            if s == "finalize" {
                Err(io::Error::other("injected failure"))
            } else {
                Ok(())
            }
        });
        assert!(matches!(
            result,
            Err(BackupError::ApplyFailed {
                rolled_back: true,
                ..
            })
        ));
        assert!(!exists(&f.db));
        assert!(!exists(&f.root));
    }

    #[test]
    fn staged_data_that_changed_after_verification_is_refused_without_touching_live_data() {
        let f = fixture(true);
        fs::write(&f.marker.items[0].staged, b"tampered staged database").unwrap();
        assert!(matches!(
            apply_blocking(&f.db, &key(), Some("r1"), &no_hook),
            Err(BackupError::StagedRestoreUnusable(_))
        ));
        assert_old_state(&f);

        let f = fixture(true);
        fs::remove_dir_all(&f.marker.items[1].staged).unwrap();
        assert!(matches!(
            apply_blocking(&f.db, &key(), Some("r1"), &no_hook),
            Err(BackupError::StagedRestoreUnusable(_))
        ));
        assert_old_state(&f);
        // The documented way out: drop the restore and carry on with the current data.
        cancel_staged_restore(&f.db, &key()).unwrap();
        assert!(!exists(&pending_marker_path(&f.db)));
        assert_old_state(&f);
    }

    #[test]
    fn a_database_recreated_during_the_swap_is_not_overwritten() {
        let f = fixture(true);
        let fired = Cell::new(false);
        // After the old database was moved out, "the application" wrongly creates a new one.
        let result = apply_blocking(&f.db, &key(), Some("r1"), &|s| {
            if s == "move-in:database" && !fired.replace(true) {
                fs::write(&f.db, b"created by a process that ignored the contract")?;
            }
            Ok(())
        });
        match result {
            Err(BackupError::ApplyFailed {
                rolled_back: false, ..
            }) => {}
            other => panic!("expected an unresolved failure, got {other:?}"),
        }
        assert_eq!(
            fs::read(&f.db).unwrap(),
            b"created by a process that ignored the contract"
        );
        assert_eq!(
            fs::read(&f.marker.items[0].previous).unwrap(),
            OLD_DB,
            "the real previous database is safe"
        );
        assert!(
            exists(&pending_marker_path(&f.db)),
            "the restore stays pending for manual resolution"
        );
    }

    #[test]
    fn markers_that_point_outside_their_own_folders_are_rejected() {
        let f = fixture(true);
        let outside = f.db.with_file_name("victim.txt");
        fs::write(&outside, b"unrelated").unwrap();

        let mut marker = f.marker.clone();
        marker.items[1].previous = outside.clone();
        write_pending(&f.db, &key(), &marker).unwrap();
        assert!(matches!(
            apply_blocking(&f.db, &key(), Some("r1"), &no_hook),
            Err(BackupError::StagedRestoreUnusable(_))
        ));

        let mut marker = f.marker.clone();
        marker.items[0].target = f.db.with_file_name("other.db");
        write_pending(&f.db, &key(), &marker).unwrap();
        assert!(matches!(
            apply_blocking(&f.db, &key(), Some("r1"), &no_hook),
            Err(BackupError::StagedRestoreUnusable(_))
        ));

        let mut marker = f.marker.clone();
        marker.staging_dirs = vec![f.db.parent().unwrap().to_path_buf()];
        write_pending(&f.db, &key(), &marker).unwrap();
        assert!(matches!(
            apply_blocking(&f.db, &key(), Some("r1"), &no_hook),
            Err(BackupError::StagedRestoreUnusable(_))
        ));

        fs::write(pending_marker_path(&f.db), b"{ not json").unwrap();
        assert!(matches!(
            apply_blocking(&f.db, &key(), Some("r1"), &no_hook),
            Err(BackupError::StagedRestoreUnusable(_))
        ));
        assert_old_state(&f);
        assert_eq!(fs::read(&outside).unwrap(), b"unrelated");
        // An unreadable marker is set aside, not deleted.
        cancel_staged_restore(&f.db, &key()).unwrap();
        assert!(!exists(&pending_marker_path(&f.db)));
        assert_eq!(
            apply_blocking(&f.db, &key(), Some("r1"), &no_hook).unwrap(),
            ApplyOutcome::NothingPending
        );
    }

    #[test]
    fn a_marker_for_another_restore_is_set_aside_and_its_staged_copy_removed() {
        for expected in [Some("another"), None] {
            let f = fixture(true);
            let ApplyOutcome::SetAside(aside) =
                apply_blocking(&f.db, &key(), expected, &no_hook).unwrap()
            else {
                panic!("expected the marker to be set aside")
            };
            assert_eq!(aside.restore_id, "r1");
            assert!(aside.staged_data_removed);
            assert_old_state(&f);
            assert!(!exists(&pending_marker_path(&f.db)));
            assert!(read_pending(&f.db, &key()).unwrap().is_none());
            let kept = fs::read_to_string(&aside.kept_as).unwrap();
            assert!(kept.contains("r1"), "the marker is kept for a look");
            assert!(
                !exists(&f.marker.staging_dirs[0]),
                "no copy of the data is left"
            );
            assert_eq!(
                apply_blocking(&f.db, &key(), expected, &no_hook).unwrap(),
                ApplyOutcome::NothingPending
            );
        }
    }

    #[test]
    fn a_replayed_marker_rolls_nothing_back_and_keeps_the_replaced_data() {
        let f = fixture(true);
        let staged_db = f.marker.items[0].staged.clone();
        let ApplyOutcome::Applied(_) = apply_blocking(&f.db, &key(), Some("r1"), &no_hook).unwrap()
        else {
            panic!("expected a restore")
        };
        // The marker and the staged database are put back; the restore is no
        // longer the one expected.
        write_pending(&f.db, &key(), &f.marker).unwrap();
        fs::create_dir_all(staged_db.parent().unwrap()).unwrap();
        fs::write(&staged_db, NEW_DB).unwrap();
        let outcome = apply_blocking(&f.db, &key(), None, &no_hook).unwrap();
        assert!(matches!(outcome, ApplyOutcome::SetAside(_)), "{outcome:?}");
        assert_new_state(&f);
        assert!(!exists(&staged_db));
        assert_eq!(
            fs::read(&f.marker.items[0].previous).unwrap(),
            OLD_DB,
            "the data the real restore replaced is kept"
        );
    }

    #[test]
    fn an_unexpected_marker_whose_swap_began_is_left_alone() {
        let f = fixture(true);
        let mut marker = f.marker.clone();
        marker.state = PendingState::Swapping;
        for item in &mut marker.items {
            item.original_present = Some(true);
        }
        write_pending(&f.db, &key(), &marker).unwrap();
        let refused = apply_blocking(&f.db, &key(), Some("another"), &no_hook);
        assert!(
            matches!(refused, Err(BackupError::RestoreNotExpected(_))),
            "{refused:?}"
        );
        assert_old_state(&f);
        assert!(exists(&pending_marker_path(&f.db)));
        assert!(exists(&f.marker.items[0].staged));
    }

    #[test]
    fn an_unexpected_swap_can_be_undone_and_nothing_is_deleted() {
        for step in STEPS.iter().filter(|s| **s != "commit") {
            let f = fixture(true);
            let crashed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                apply_blocking(&f.db, &key(), Some("r1"), &|s| {
                    if s == *step {
                        panic!("simulated crash at {s}")
                    } else {
                        Ok(())
                    }
                })
            }));
            assert!(crashed.is_err(), "{step}");
            // The restore is no longer the one expected: the start stops.
            assert!(matches!(
                apply_blocking(&f.db, &key(), None, &no_hook),
                Err(BackupError::RestoreNotExpected(_))
            ));
            assert_eq!(unexpected_swap(&f.db, &key(), Some("r1")).unwrap(), None);
            let shown = unexpected_swap(&f.db, &key(), None)
                .unwrap()
                .expect("shown");
            assert_eq!(shown.restore_id, "r1");
            assert!(undo_unexpected_swap(&f.db, &key(), None, "another").is_err());

            assert!(!undone_swap_recorded(&f.db, &key(), "r1"));
            // Copies of the signed marker, under any name, are not a record.
            for copy in [
                "restore-undone-copy.json",
                "restore-undo-finished-copy.json",
            ] {
                fs::copy(pending_marker_path(&f.db), f.db.with_file_name(copy)).unwrap();
            }
            assert!(
                !undone_swap_recorded(&f.db, &key(), "r1"),
                "{step}: a copy is no undo"
            );
            let undone = undo_unexpected_swap(&f.db, &key(), None, "r1").unwrap();
            assert!(undone_swap_recorded(&f.db, &key(), "r1"));
            assert!(!undone_swap_recorded(&f.db, &key(), "another"));
            let other = MarkerKey::derive(b"some other installation secret").unwrap();
            assert!(
                !undone_swap_recorded(&f.db, &other, "r1"),
                "only a signed record counts"
            );
            assert_old_state(&f);
            assert!(!exists(&pending_marker_path(&f.db)), "{step}");
            assert!(fs::read_to_string(&undone.kept_as).unwrap().contains("r1"));
            assert_eq!(
                fs::read(&f.marker.items[0].staged).unwrap(),
                NEW_DB,
                "{step}: what it moved in is kept"
            );
            assert_eq!(undone.kept_data, f.marker.staging_dirs);
            assert_eq!(
                apply_blocking(&f.db, &key(), None, &no_hook).unwrap(),
                ApplyOutcome::NothingPending
            );
        }
    }

    #[test]
    fn a_marker_that_cannot_be_read_is_never_applied() {
        let f = fixture(true);
        let marker = pending_marker_path(&f.db);
        fs::remove_file(&marker).unwrap();
        fs::create_dir(&marker).unwrap(); // reading it fails, it is not "nothing"
        assert!(apply_blocking(&f.db, &key(), Some("r1"), &no_hook).is_err());
        assert_old_state(&f);
    }

    #[test]
    fn cancelling_removes_staged_data_but_not_once_the_swap_has_begun() {
        let f = fixture(true);
        cancel_staged_restore(&f.db, &key()).unwrap();
        assert!(!exists(&f.marker.staging_dirs[0]));
        assert_old_state(&f);

        let f = fixture(true);
        let mut marker = f.marker.clone();
        marker.state = PendingState::Swapping;
        marker
            .items
            .iter_mut()
            .for_each(|i| i.original_present = Some(true));
        write_pending(&f.db, &key(), &marker).unwrap();
        assert!(matches!(
            cancel_staged_restore(&f.db, &key()),
            Err(BackupError::ApplyFailed { .. })
        ));
        assert!(exists(&f.marker.staging_dirs[0]));
    }

    #[test]
    fn unsigned_tampered_or_foreign_markers_are_refused_and_set_aside() {
        let f = fixture(true);
        let outside = f.db.with_file_name("victim.txt");
        fs::write(&outside, b"unrelated").unwrap();
        let path = pending_marker_path(&f.db);

        // A plain (unsigned) marker, as a planting process would write it.
        fs::write(&path, serde_json::to_vec(&f.marker).unwrap()).unwrap();
        assert!(matches!(
            apply_blocking(&f.db, &key(), Some("r1"), &no_hook),
            Err(BackupError::StagedRestoreUnusable(_))
        ));

        // A correctly signed marker whose payload was then edited.
        write_pending(&f.db, &key(), &f.marker).unwrap();
        let mut sealed: SignedMarker = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let mut marker: PendingRestore = serde_json::from_str(&sealed.payload).unwrap();
        marker.items[1].target = outside.clone();
        sealed.payload = serde_json::to_string(&marker).unwrap();
        fs::write(&path, serde_json::to_vec(&sealed).unwrap()).unwrap();
        assert!(matches!(
            apply_blocking(&f.db, &key(), Some("r1"), &no_hook),
            Err(BackupError::StagedRestoreUnusable(_))
        ));

        // A marker signed by another installation's key.
        let other = MarkerKey::derive(b"some other installation secret").unwrap();
        write_pending(&f.db, &other, &f.marker).unwrap();
        assert!(matches!(
            apply_blocking(&f.db, &key(), Some("r1"), &no_hook),
            Err(BackupError::StagedRestoreUnusable(_))
        ));
        assert!(matches!(
            read_pending(&f.db, &key()),
            Err(BackupError::StagedRestoreUnusable(_))
        ));

        // Nothing was touched, and cancelling sets the marker aside without
        // acting on the paths it names (the staged data is left alone).
        assert_old_state(&f);
        cancel_staged_restore(&f.db, &key()).unwrap();
        assert!(!exists(&path));
        assert!(exists(&f.marker.staging_dirs[0]));
        assert_eq!(fs::read(&outside).unwrap(), b"unrelated");
    }

    #[test]
    fn remove_restore_dir_refuses_other_paths() {
        let dir = tempfile::tempdir().unwrap();
        let precious = std::path::absolute(dir.path()).unwrap().join("precious");
        fs::create_dir_all(&precious).unwrap();
        assert!(matches!(
            remove_restore_dir(&precious),
            Err(BackupError::Invalid(_))
        ));
        assert!(exists(&precious));
    }
}
