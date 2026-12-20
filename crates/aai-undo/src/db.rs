//! SQL text (all constants) and row mapping.

use crate::error::{UndoError, UndoResult};
use crate::types::{AfterState, FileRecord, RunInfo};
use aai_core::id::{EmployeeId, RunId};
use aai_storage::{parse_ts, sqlx};
use sqlx::Row;
use sqlx::sqlite::SqliteRow;
use std::path::PathBuf;

pub(crate) const INSERT_RUN: &str = "INSERT INTO undo_runs (run_id, employee_id, kept, created_at) \
     VALUES (?, ?, 0, ?) ON CONFLICT(run_id) DO NOTHING";
pub(crate) const RUN_EMPLOYEE: &str = "SELECT employee_id FROM undo_runs WHERE run_id = ?";
pub(crate) const RUN_INFO: &str = "SELECT r.run_id, r.employee_id, r.kept, r.created_at, \
     (SELECT COUNT(*) FROM undo_files f WHERE f.run_id = r.run_id) AS files \
     FROM undo_runs r WHERE r.run_id = ?";
pub(crate) const RECENT_RUNS: &str = "SELECT r.run_id, r.employee_id, r.kept, r.created_at, \
     (SELECT COUNT(*) FROM undo_files f WHERE f.run_id = r.run_id) AS files \
     FROM undo_runs r ORDER BY r.created_at DESC, r.run_id DESC LIMIT ?";
pub(crate) const SET_KEPT: &str = "UPDATE undo_runs SET kept = ? WHERE run_id = ?";

pub(crate) const INSERT_BLOB: &str = "INSERT INTO undo_blobs (hash, size, created_at) VALUES (?, ?, ?) \
     ON CONFLICT(hash) DO NOTHING";

pub(crate) const FILE_EXISTS: &str = "SELECT 1 FROM undo_files WHERE run_id = ? AND path = ?";
pub(crate) const FILE_BEFORE: &str =
    "SELECT before_hash FROM undo_files WHERE run_id = ? AND path = ?";
pub(crate) const INSERT_FILE: &str = "INSERT INTO undo_files \
     (run_id, path, root, rel_path, before_hash, captured_at) VALUES (?, ?, ?, ?, ?, ?) \
     ON CONFLICT(run_id, path) DO NOTHING";
pub(crate) const SET_AFTER: &str =
    "UPDATE undo_files SET after_state = ?, after_hash = ? WHERE run_id = ? AND path = ?";
pub(crate) const SET_RESTORED: &str =
    "UPDATE undo_files SET restored_at = ? WHERE run_id = ? AND path = ?";
pub(crate) const RUN_FILES: &str = "SELECT run_id, path, root, rel_path, before_hash, after_state, \
     after_hash, captured_at, restored_at FROM undo_files WHERE run_id = ? ORDER BY rel_path, path";
pub(crate) const ONE_FILE: &str = "SELECT run_id, path, root, rel_path, before_hash, after_state, \
     after_hash, captured_at, restored_at FROM undo_files WHERE run_id = ? AND path = ?";

// Per-step versions (rewind).
pub(crate) const INSERT_VERSION: &str = "INSERT INTO undo_versions (run_id, path, step, at) \
     VALUES (?, ?, ?, ?) ON CONFLICT(run_id, path, step) WHERE archived_by IS NULL DO NOTHING";
/// Fill in the newest current version of a path (the step being written).
pub(crate) const SET_VERSION_AFTER: &str = "UPDATE undo_versions SET after_state = ?, after_hash = ? \
     WHERE id = (SELECT id FROM undo_versions WHERE run_id = ? AND path = ? AND archived_by IS NULL \
     ORDER BY step DESC LIMIT 1)";
pub(crate) const VERSION_AT: &str = "SELECT step, after_state, after_hash FROM undo_versions \
     WHERE run_id = ? AND path = ? AND archived_by IS NULL AND step <= ? ORDER BY step DESC LIMIT 1";
pub(crate) const ANY_VERSIONS: &str =
    "SELECT COUNT(*) FROM undo_versions WHERE run_id = ? AND path = ?";
pub(crate) const ARCHIVE_VERSIONS: &str = "UPDATE undo_versions SET archived_by = ? \
     WHERE run_id = ? AND step > ? AND archived_by IS NULL";

pub(crate) const INSERT_RESTORE: &str = "INSERT INTO undo_restores \
     (id, run_id, path, outcome, detail, forced, replaced_hash, actor_kind, actor_id, session_id, at) \
     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)";

// Retention.
pub(crate) const EXPIRED_RUNS: &str =
    "SELECT run_id FROM undo_runs WHERE kept = 0 AND created_at < ? ORDER BY created_at, run_id";
pub(crate) const OLDEST_UNKEPT_RUN: &str =
    "SELECT run_id FROM undo_runs WHERE kept = 0 ORDER BY created_at, run_id LIMIT 1";
pub(crate) const DELETE_RUN: &str = "DELETE FROM undo_runs WHERE run_id = ?";
/// Bytes of every blob still referenced by a file or restore record.
pub(crate) const REFERENCED_BYTES: &str = "SELECT COALESCE(SUM(size), 0) FROM undo_blobs b WHERE \
     EXISTS (SELECT 1 FROM undo_files f WHERE f.before_hash = b.hash) \
     OR EXISTS (SELECT 1 FROM undo_files f WHERE f.after_hash = b.hash) \
     OR EXISTS (SELECT 1 FROM undo_restores r WHERE r.replaced_hash = b.hash) \
     OR EXISTS (SELECT 1 FROM undo_versions v WHERE v.after_hash = b.hash)";
pub(crate) const UNREFERENCED_BLOBS: &str = "SELECT hash, size FROM undo_blobs b WHERE \
     NOT EXISTS (SELECT 1 FROM undo_files f WHERE f.before_hash = b.hash) \
     AND NOT EXISTS (SELECT 1 FROM undo_files f WHERE f.after_hash = b.hash) \
     AND NOT EXISTS (SELECT 1 FROM undo_restores r WHERE r.replaced_hash = b.hash) \
     AND NOT EXISTS (SELECT 1 FROM undo_versions v WHERE v.after_hash = b.hash)";
pub(crate) const DELETE_BLOB: &str = "DELETE FROM undo_blobs WHERE hash = ?";
pub(crate) const BLOB_SIZE: &str = "SELECT size FROM undo_blobs WHERE hash = ?";

fn corrupt(what: &str, e: impl std::fmt::Display) -> UndoError {
    UndoError::Corrupt(format!("{what}: {e}"))
}

pub(crate) fn parse_run_id(s: &str) -> UndoResult<RunId> {
    s.parse().map_err(|e| corrupt(&format!("run id {s:?}"), e))
}

pub(crate) fn parse_employee(s: &str) -> UndoResult<EmployeeId> {
    s.parse()
        .map_err(|e| corrupt(&format!("employee id {s:?}"), e))
}

pub(crate) fn file_from_row(row: &SqliteRow) -> UndoResult<FileRecord> {
    let state: String = row.try_get("after_state")?;
    let after_hash: Option<String> = row.try_get("after_hash")?;
    let after = match (state.as_str(), after_hash) {
        ("unrecorded", _) => AfterState::Unrecorded,
        ("absent", _) => AfterState::Absent,
        ("present", Some(hash)) => AfterState::Present { hash },
        (other, _) => return Err(corrupt("after_state", other)),
    };
    let restored_at: Option<String> = row.try_get("restored_at")?;
    Ok(FileRecord {
        run_id: parse_run_id(&row.try_get::<String, _>("run_id")?)?,
        path: PathBuf::from(row.try_get::<String, _>("path")?),
        root: PathBuf::from(row.try_get::<String, _>("root")?),
        rel_path: row.try_get("rel_path")?,
        before_hash: row.try_get("before_hash")?,
        after,
        captured_at: parse_ts(&row.try_get::<String, _>("captured_at")?)?,
        restored_at: restored_at.as_deref().map(parse_ts).transpose()?,
    })
}

pub(crate) fn run_from_row(row: &SqliteRow) -> UndoResult<RunInfo> {
    Ok(RunInfo {
        run_id: parse_run_id(&row.try_get::<String, _>("run_id")?)?,
        employee_id: parse_employee(&row.try_get::<String, _>("employee_id")?)?,
        kept: row.try_get::<i64, _>("kept")? != 0,
        created_at: parse_ts(&row.try_get::<String, _>("created_at")?)?,
        files: u64::try_from(row.try_get::<i64, _>("files")?)
            .map_err(|e| corrupt("file count", e))?,
    })
}
