//! Public value types.

use aai_core::id::{EmployeeId, RunId};
use aai_security::ActorRef;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Defaults: 64 MiB per file.
pub const DEFAULT_MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;

/// How the service is set up by the caller.
#[derive(Debug, Clone)]
pub struct UndoConfig {
    /// Folder for the content-addressed snapshot store, under app data
    /// (never inside a company workspace).
    pub store_dir: PathBuf,
    /// Folders snapshots and restores may touch (company workspaces).
    pub roots: Vec<PathBuf>,
    /// Larger files are refused with `UndoError::TooLarge`.
    pub max_file_bytes: u64,
}

impl UndoConfig {
    pub fn new(store_dir: impl Into<PathBuf>, roots: Vec<PathBuf>) -> Self {
        Self {
            store_dir: store_dir.into(),
            roots,
            max_file_bytes: DEFAULT_MAX_FILE_BYTES,
        }
    }
}

/// Result of `snapshot_before_write`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Snapshot {
    pub path: PathBuf,
    pub rel_path: String,
    /// False when the run had already snapshotted this path (the first
    /// snapshot is kept; later writes do not replace it).
    pub first: bool,
    /// Whether the file existed before the run first wrote it.
    pub existed_before: bool,
}

/// What the run left behind, as recorded after its writes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum AfterState {
    /// `record_after_write` / `finish_run` was never called for this file.
    Unrecorded,
    Absent,
    Present {
        hash: String,
    },
}

/// A file of a run as a person saw it when they decided to restore the run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeenFile {
    pub path: PathBuf,
    pub after: AfterState,
}

/// One file a run touched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileRecord {
    pub run_id: RunId,
    pub path: PathBuf,
    pub root: PathBuf,
    pub rel_path: String,
    /// `None`: the file did not exist before the run.
    pub before_hash: Option<String>,
    pub after: AfterState,
    pub captured_at: DateTime<Utc>,
    pub restored_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Created,
    Modified,
    Deleted,
    Unchanged,
}

/// Where the "after" side of a change came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AfterSource {
    /// What the run wrote, as recorded.
    Recorded,
    /// Nothing recorded; the file as it is on disk now.
    Disk,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Diff {
    /// Unified diff (empty when unchanged).
    Text { unified: String },
    /// Binary, too large or too different to show line by line.
    Summary {
        reason: String,
        before_size: Option<u64>,
        before_hash: Option<String>,
        after_size: Option<u64>,
        after_hash: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileChange {
    pub file: FileRecord,
    pub kind: ChangeKind,
    pub after_source: AfterSource,
    pub diff: Diff,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RunInfo {
    pub run_id: RunId,
    pub employee_id: EmployeeId,
    pub kept: bool,
    pub created_at: DateTime<Utc>,
    pub files: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RunChanges {
    pub run: RunInfo,
    pub files: Vec<FileChange>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RestoreOptions {
    /// Overwrite files the owner changed after the run.
    pub force: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RestoreOutcome {
    /// Prior content written back.
    Restored,
    /// The run created the file; it was deleted.
    Removed,
    /// The file already holds its prior content; nothing written.
    AlreadyRestored,
    /// The file changed after the run; left alone (use `force`).
    Conflict,
    /// Something went wrong; `detail` says what. Nothing else was skipped.
    Failed,
}

impl RestoreOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            RestoreOutcome::Restored => "restored",
            RestoreOutcome::Removed => "removed",
            RestoreOutcome::AlreadyRestored => "already_restored",
            RestoreOutcome::Conflict => "conflict",
            RestoreOutcome::Failed => "failed",
        }
    }
}

/// One file's restore, ready for the audit trail (action
/// `files.restore`, target = path, outcome, detail, actor).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RestoreRecord {
    pub id: String,
    pub run_id: RunId,
    pub employee_id: EmployeeId,
    pub path: PathBuf,
    pub rel_path: String,
    pub outcome: RestoreOutcome,
    pub detail: String,
    pub forced: bool,
    /// Hash of the content the restore overwrote, kept in the store.
    pub replaced_hash: Option<String>,
    pub actor: ActorRef,
    pub at: DateTime<Utc>,
}

/// Retention limits; `None` means no limit of that kind.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Retention {
    pub max_age_days: Option<u32>,
    pub max_total_bytes: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct PruneReport {
    pub runs_removed: Vec<RunId>,
    pub blobs_removed: u64,
    pub bytes_freed: u64,
    /// Bytes still held after pruning (kept runs may exceed the cap).
    pub bytes_remaining: u64,
}
