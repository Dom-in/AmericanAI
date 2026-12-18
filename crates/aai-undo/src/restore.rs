//! Putting files back as they were before a run.

use crate::db;
use crate::error::{UndoError, UndoResult};
use crate::store::{DiskState, read_state, write_atomic};
use crate::types::{
    AfterState, FileRecord, RestoreOptions, RestoreOutcome, RestoreRecord, RunInfo,
};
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
        let mut out = Vec::new();
        for file in self.files(run_id).await? {
            out.push(self.restore_one(&run, file, actor, options).await?);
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
        self.restore_one(&run, file, actor, options).await
    }

    async fn restore_one(
        &self,
        run: &RunInfo,
        file: FileRecord,
        actor: &Actor,
        options: RestoreOptions,
    ) -> UndoResult<RestoreRecord> {
        let now = now();
        let at = ts(now);
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let (outcome, detail, replaced_hash) = match self.apply(&mut tx, &file, options, &at).await
        {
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
        if matches!(outcome, RestoreOutcome::Restored | RestoreOutcome::Removed) {
            sqlx::query(db::SET_RESTORED)
                .bind(&at)
                .bind(run.run_id.to_string())
                .bind(path)
                .execute(&mut *tx)
                .await?;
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
        options: RestoreOptions,
        at: &str,
    ) -> UndoResult<(RestoreOutcome, String, Option<String>)> {
        // Re-check: a folder on the way may have become a link since.
        let resolved = self.roots.resolve(&file.path)?;
        if resolved.abs != file.path {
            return Err(UndoError::refused(
                &file.path,
                format!("now resolves to {}", resolved.abs.display()),
            ));
        }
        let current = read_state(&resolved.abs, self.max_file_bytes)?;
        if current.hash() == file.before_hash.as_deref() {
            return Ok((
                RestoreOutcome::AlreadyRestored,
                "the file already holds its content from before the run".into(),
                None,
            ));
        }
        let conflict = match (&file.after, &current) {
            (AfterState::Unrecorded, _) => {
                Some("what the run wrote was never recorded, so later edits cannot be ruled out")
            }
            (AfterState::Absent, DiskState::Absent) => None,
            (AfterState::Present { hash }, DiskState::Present { hash: now, .. }) if hash == now => {
                None
            }
            _ => Some("the file was changed after the run"),
        };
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
        let outcome = match &file.before_hash {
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
            detail = match outcome {
                RestoreOutcome::Removed => "the run created this file; deleted".into(),
                _ => "content from before the run written back".into(),
            };
        }
        Ok((outcome, detail, replaced))
    }
}

fn require_human(actor: &Actor) -> UndoResult<()> {
    if actor.is_human() {
        Ok(())
    } else {
        Err(UndoError::NotHuman(actor.kind().as_str()))
    }
}
