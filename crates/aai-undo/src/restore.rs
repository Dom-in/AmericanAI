//! Putting files back as they were before a run (or, for a rewind, after
//! one of its steps).

use crate::db;
use crate::error::{UndoError, UndoResult};
use crate::store::{DiskState, read_state, write_atomic};
use crate::types::{
    AfterState, FileRecord, RestoreOptions, RestoreOutcome, RestoreRecord, RunInfo, SeenFile,
};

/// What a file is put back to.
pub(crate) enum Target {
    Content(String),
    Absent,
    /// Not known: the file is left alone and the record says why.
    Unknown(String),
}

impl Target {
    /// The file as it was before its run.
    fn before(file: &FileRecord) -> Self {
        match &file.before_hash {
            Some(h) => Target::Content(h.clone()),
            None => Target::Absent,
        }
    }

    fn hash(&self) -> Option<&str> {
        match self {
            Target::Content(h) => Some(h),
            Target::Absent | Target::Unknown(_) => None,
        }
    }
}

/// A full undo, or a rewind to after a step (`label`, e.g. "after step 3").
pub(crate) enum Mode {
    Undo,
    Rewind { label: String },
}

/// Why a file cannot be overwritten without `force`: what the run left is
/// not what is there now (or was never recorded).
pub(crate) fn conflict_reason(after: &AfterState, current: &DiskState) -> Option<&'static str> {
    match (after, current) {
        (AfterState::Unrecorded, _) => {
            Some("what the run wrote was never recorded, so later edits cannot be ruled out")
        }
        (AfterState::Absent, DiskState::Absent) => None,
        (AfterState::Present { hash }, DiskState::Present { hash: now, .. }) if hash == now => None,
        _ => Some("the file was changed after the run"),
    }
}
use crate::{Undo, now};
use aai_core::id::RunId;
use aai_security::Actor;
use aai_storage::{sqlx, ts};
use sqlx::{Sqlite, Transaction};
use std::path::Path;

impl Undo {
    /// Restore every file of the run. Files that changed after the run are
    /// reported as conflicts and left alone unless `options.force`. One
    /// record per file, in path order; a file that fails does not stop the
    /// others (its record says `Failed` and why).
    pub async fn restore_run(
        &self,
        run_id: RunId,
        actor: &Actor,
        options: RestoreOptions,
    ) -> UndoResult<Vec<RestoreRecord>> {
        require_human(actor)?;
        let run = self.run(run_id).await?;
        let files = self.files(run_id).await?;
        self.restore_files(&run, files, actor, options).await
    }

    /// Restore every file of the run, but only when the run's files are
    /// still exactly the ones in `seen` (same paths, each left the same way).
    /// Otherwise nothing is touched and the answer is `FilesChanged`. The
    /// files that were compared are the ones restored: a write that lands in
    /// between is found as a conflict on that file.
    pub async fn restore_seen_run(
        &self,
        run_id: RunId,
        seen: &[SeenFile],
        actor: &Actor,
        options: RestoreOptions,
    ) -> UndoResult<Vec<RestoreRecord>> {
        require_human(actor)?;
        let run = self.run(run_id).await?;
        let files = self.files(run_id).await?;
        let same = files.len() == seen.len()
            && files
                .iter()
                .all(|f| seen.iter().any(|s| s.path == f.path && s.after == f.after));
        if !same {
            return Err(UndoError::FilesChanged);
        }
        self.restore_files(&run, files, actor, options).await
    }

    async fn restore_files(
        &self,
        run: &RunInfo,
        files: Vec<FileRecord>,
        actor: &Actor,
        options: RestoreOptions,
    ) -> UndoResult<Vec<RestoreRecord>> {
        let mut out = Vec::new();
        for file in files {
            let target = Target::before(&file);
            out.push(
                self.restore_one(run, file, target, Mode::Undo, actor, options)
                    .await?,
            );
        }
        Ok(out)
    }

    /// Restore a single file of the run.
    pub async fn restore_file(
        &self,
        run_id: RunId,
        path: &Path,
        actor: &Actor,
        options: RestoreOptions,
    ) -> UndoResult<RestoreRecord> {
        require_human(actor)?;
        let run = self.run(run_id).await?;
        let file = self.file(run_id, path).await?;
        let target = Target::before(&file);
        self.restore_one(&run, file, target, Mode::Undo, actor, options)
            .await
    }

    /// Put one file back to `target` and record it. In `Mode::Undo` a file
    /// put back is marked restored; in `Mode::Rewind` the run's recorded end
    /// state becomes what the file now holds, so a later undo of the whole
    /// run sees no false conflict.
    pub(crate) async fn restore_one(
        &self,
        run: &RunInfo,
        file: FileRecord,
        target: Target,
        mode: Mode,
        actor: &Actor,
        options: RestoreOptions,
    ) -> UndoResult<RestoreRecord> {
        let now = now();
        let at = ts(now);
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let applied = match &target {
            Target::Unknown(reason) => Ok((
                RestoreOutcome::Failed,
                format!("{reason}; left unchanged"),
                None,
            )),
            _ => {
                self.apply(&mut tx, &file, &target, &mode, options, &at)
                    .await
            }
        };
        let (outcome, detail, replaced_hash) = match applied {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!(path = %file.path.display(), error = %e, "restore of a file failed");
                (RestoreOutcome::Failed, e.to_string(), None)
            }
        };
        let record = RestoreRecord {
            id: uuid::Uuid::now_v7().to_string(),
            run_id: run.run_id,
            employee_id: run.employee_id,
            path: file.path.clone(),
            rel_path: file.rel_path.clone(),
            outcome,
            detail,
            forced: options.force,
            replaced_hash,
            actor: actor.to_ref(),
            at: now,
        };
        let path = file
            .path
            .to_str()
            .ok_or_else(|| UndoError::refused(&file.path, "path is not valid Unicode"))?;
        sqlx::query(db::INSERT_RESTORE)
            .bind(&record.id)
            .bind(run.run_id.to_string())
            .bind(path)
            .bind(outcome.as_str())
            .bind(&record.detail)
            .bind(i64::from(options.force))
            .bind(record.replaced_hash.as_deref())
            .bind(record.actor.kind().as_str())
            .bind(record.actor.id())
            .bind(record.actor.session_id())
            .bind(&at)
            .execute(&mut *tx)
            .await?;
        let put_back = matches!(outcome, RestoreOutcome::Restored | RestoreOutcome::Removed);
        match mode {
            Mode::Undo if put_back => {
                sqlx::query(db::SET_RESTORED)
                    .bind(&at)
                    .bind(run.run_id.to_string())
                    .bind(path)
                    .execute(&mut *tx)
                    .await?;
            }
            Mode::Rewind { .. } if put_back || outcome == RestoreOutcome::AlreadyRestored => {
                sqlx::query(db::SET_AFTER)
                    .bind(if target.hash().is_some() {
                        "present"
                    } else {
                        "absent"
                    })
                    .bind(target.hash())
                    .bind(run.run_id.to_string())
                    .bind(path)
                    .execute(&mut *tx)
                    .await?;
            }
            _ => {}
        }
        tx.commit().await?;
        Ok(record)
    }

    /// Decide and, unless refused, write. Returns outcome, detail and the
    /// hash of overwritten content.
    async fn apply(
        &self,
        tx: &mut Transaction<'static, Sqlite>,
        file: &FileRecord,
        target: &Target,
        mode: &Mode,
        options: RestoreOptions,
        at: &str,
    ) -> UndoResult<(RestoreOutcome, String, Option<String>)> {
        let when = match mode {
            Mode::Undo => "before the run",
            Mode::Rewind { label } => label.as_str(),
        };
        // Re-check: a folder on the way may have become a link since.
        let resolved = self.roots.resolve(&file.path)?;
        if resolved.abs != file.path {
            return Err(UndoError::refused(
                &file.path,
                format!("now resolves to {}", resolved.abs.display()),
            ));
        }
        let current = read_state(&resolved.abs, self.max_file_bytes)?;
        if current.hash() == target.hash() {
            return Ok((
                RestoreOutcome::AlreadyRestored,
                format!("the file already holds its content from {when}"),
                None,
            ));
        }
        let conflict = conflict_reason(&file.after, &current);
        let mut detail = String::new();
        if let Some(reason) = conflict {
            if !options.force {
                return Ok((
                    RestoreOutcome::Conflict,
                    format!("{reason}; left unchanged (restore with force to overwrite)"),
                    None,
                ));
            }
            detail = format!("{reason}; overwritten because force was set");
        }
        let replaced = match &current {
            DiskState::Present { hash, bytes } => {
                self.put_blob(tx, hash, bytes, at).await?;
                Some(hash.clone())
            }
            DiskState::Absent => None,
        };
        let outcome = match target.hash() {
            Some(hash) => {
                let bytes = self.store.get(hash)?;
                write_atomic(&resolved.abs, &bytes)?;
                RestoreOutcome::Restored
            }
            None => {
                if current != DiskState::Absent {
                    std::fs::remove_file(&resolved.abs).map_err(|e| {
                        UndoError::io(format!("deleting {}", resolved.abs.display()), e)
                    })?;
                }
                RestoreOutcome::Removed
            }
        };
        if detail.is_empty() {
            detail = match (outcome, mode) {
                (RestoreOutcome::Removed, Mode::Undo) => {
                    "the run created this file; deleted".into()
                }
                (RestoreOutcome::Removed, Mode::Rewind { .. }) => {
                    format!("the file did not exist {when}; deleted")
                }
                _ => format!("content from {when} written back"),
            };
        }
        Ok((outcome, detail, replaced))
    }
}

/// A floor, not the authorisation: restores and rewinds are authorised by
/// the security service in aai-app (`files.restore`, `run.rewind`), which
/// knows the user's role and company scope. This check stays so that no
/// caller that skips that step can restore as an AI employee or the system.
pub(crate) fn require_human(actor: &Actor) -> UndoResult<()> {
    if actor.is_human() {
        Ok(())
    } else {
        Err(UndoError::NotHuman(actor.kind().as_str()))
    }
}
