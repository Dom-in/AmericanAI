//! Listing runs and what they changed.

use crate::Undo;
use crate::db;
use crate::diff::unified;
use crate::error::{UndoError, UndoResult};
use crate::store::{DiskState, read_state};
use crate::types::{
    AfterSource, AfterState, ChangeKind, Diff, FileChange, FileRecord, RunChanges, RunInfo,
};
use aai_core::id::RunId;
use aai_storage::sqlx;
use std::path::Path;

/// Larger sides are summarised rather than diffed line by line.
const MAX_DIFF_BYTES: usize = 4 * 1024 * 1024;

impl Undo {
    pub async fn run(&self, run_id: RunId) -> UndoResult<RunInfo> {
        let row = sqlx::query(db::RUN_INFO)
            .bind(run_id.to_string())
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| UndoError::NotFound(format!("run {run_id}")))?;
        db::run_from_row(&row)
    }

    /// Most recent runs with snapshots, newest first (`limit` clamped to 1..=500).
    pub async fn recent_runs(&self, limit: u32) -> UndoResult<Vec<RunInfo>> {
        let rows = sqlx::query(db::RECENT_RUNS)
            .bind(i64::from(limit.clamp(1, 500)))
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(db::run_from_row).collect()
    }

    /// The files a run snapshotted, ordered by relative path.
    pub async fn files(&self, run_id: RunId) -> UndoResult<Vec<FileRecord>> {
        let rows = sqlx::query(db::RUN_FILES)
            .bind(run_id.to_string())
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(db::file_from_row).collect()
    }

    pub(crate) async fn file(&self, run_id: RunId, path: &Path) -> UndoResult<FileRecord> {
        let resolved = self.roots.resolve(path)?;
        let row = sqlx::query(db::ONE_FILE)
            .bind(run_id.to_string())
            .bind(resolved.abs_str()?)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| {
                UndoError::NotFound(format!("{} in run {run_id}", resolved.abs.display()))
            })?;
        db::file_from_row(&row)
    }

    /// Every file the run touched, with a diff from before the run to what
    /// the run left (or, if that was never recorded, to the file on disk).
    pub async fn changes(&self, run_id: RunId) -> UndoResult<RunChanges> {
        let run = self.run(run_id).await?;
        let mut files = Vec::new();
        for file in self.files(run_id).await? {
            files.push(self.change_of(file)?);
        }
        Ok(RunChanges { run, files })
    }

    fn change_of(&self, file: FileRecord) -> UndoResult<FileChange> {
        let before = match &file.before_hash {
            Some(h) => Some(self.store.get(h)?),
            None => None,
        };
        let (after, after_source) = match &file.after {
            AfterState::Present { hash } => (Some(self.store.get(hash)?), AfterSource::Recorded),
            AfterState::Absent => (None, AfterSource::Recorded),
            AfterState::Unrecorded => {
                let resolved = self.roots.resolve(&file.path)?;
                match read_state(&resolved.abs, self.max_file_bytes)? {
                    DiskState::Absent => (None, AfterSource::Disk),
                    DiskState::Present { bytes, .. } => (Some(bytes), AfterSource::Disk),
                }
            }
        };
        let kind = match (&before, &after) {
            (None, None) => ChangeKind::Unchanged,
            (None, Some(_)) => ChangeKind::Created,
            (Some(_), None) => ChangeKind::Deleted,
            (Some(a), Some(b)) if a == b => ChangeKind::Unchanged,
            (Some(_), Some(_)) => ChangeKind::Modified,
        };
        let diff = diff_of(&file.rel_path, before.as_deref(), after.as_deref());
        Ok(FileChange {
            file,
            kind,
            after_source,
            diff,
        })
    }
}

fn as_text(bytes: Option<&[u8]>) -> Result<&str, &'static str> {
    let b = bytes.unwrap_or_default();
    if b.len() > MAX_DIFF_BYTES {
        return Err("too large to show line by line");
    }
    if b.iter().take(8192).any(|x| *x == 0) {
        return Err("binary file");
    }
    std::str::from_utf8(b).map_err(|_| "binary file")
}

fn diff_of(rel: &str, before: Option<&[u8]>, after: Option<&[u8]>) -> Diff {
    let summary = |reason: &str| Diff::Summary {
        reason: reason.to_string(),
        before_size: before.map(|b| b.len() as u64),
        before_hash: before.map(crate::store::sha256_hex),
        after_size: after.map(|b| b.len() as u64),
        after_hash: after.map(crate::store::sha256_hex),
    };
    let (old, new) = match (as_text(before), as_text(after)) {
        (Ok(o), Ok(n)) => (o, n),
        (Err(r), _) | (_, Err(r)) => return summary(r),
    };
    let old_label = if before.is_some() {
        format!("a/{rel}")
    } else {
        "/dev/null".to_string()
    };
    let new_label = if after.is_some() {
        format!("b/{rel}")
    } else {
        "/dev/null".to_string()
    };
    match unified(old, new, &old_label, &new_label) {
        Some(unified) => Diff::Text { unified },
        None => summary("too many changed lines to show"),
    }
}
