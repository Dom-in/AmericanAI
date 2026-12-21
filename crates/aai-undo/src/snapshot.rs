//! Capturing a file before a run writes it, and what the run left behind.

use crate::db;
use crate::error::{UndoError, UndoResult};
use crate::paths::ResolvedPath;
use crate::store::{DiskState, read_state, sha256_hex};
use crate::types::Snapshot;
use crate::{Undo, now};
use aai_core::id::{EmployeeId, RunId};
use aai_storage::{sqlx, ts};
use sqlx::{Sqlite, Transaction};
use std::path::Path;

impl Undo {
    /// Capture `path` as it is before `run_id` writes it, unless this run
    /// already captured it (the first capture is the one that counts).
    ///
    /// Call this before every file write or delete an employee's tool makes.
    /// An error means no snapshot exists; the caller should not write.
    pub async fn snapshot_before_write(
        &self,
        run_id: RunId,
        employee: EmployeeId,
        path: &Path,
    ) -> UndoResult<Snapshot> {
        let resolved = self.roots.resolve(path)?;
        let abs = resolved.abs_str()?.to_string();
        let run = run_id.to_string();

        // Cheap path for repeated writes: no file read when already captured.
        let seen: Option<Option<String>> = sqlx::query_scalar(db::FILE_BEFORE)
            .bind(&run)
            .bind(&abs)
            .fetch_optional(&self.pool)
            .await?;
        if let Some(before) = seen {
            self.check_employee(&run, employee).await?;
            return Ok(snapshot_result(&resolved, false, before.is_some()));
        }

        let state = read_state(&resolved.abs, self.max_file_bytes)?;
        self.capture(&resolved, &run, employee, &state).await
    }

    /// Record a file that a program outside the file tools (an agent app)
    /// wrote during `run_id`: `before` is what was there when the run started
    /// (`None`: no file), taken from the caller's own record because the
    /// write has already happened; what is on disk now is the run's result.
    pub async fn record_outside_write(
        &self,
        run_id: RunId,
        employee: EmployeeId,
        path: &Path,
        before: Option<Vec<u8>>,
    ) -> UndoResult<()> {
        let resolved = self.roots.resolve(path)?;
        let state = match before {
            None => DiskState::Absent,
            Some(bytes) => DiskState::Present {
                hash: sha256_hex(&bytes),
                bytes,
            },
        };
        self.capture(&resolved, &run_id.to_string(), employee, &state)
            .await?;
        self.record_after(run_id, path, false).await
    }

    /// Store `state` as what was at the path before the run, unless the run
    /// has an earlier capture of it.
    async fn capture(
        &self,
        resolved: &ResolvedPath,
        run: &str,
        employee: EmployeeId,
        state: &DiskState,
    ) -> UndoResult<Snapshot> {
        let abs = resolved.abs_str()?;
        let at = ts(now());
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        ensure_run(&mut tx, run, employee, &at).await?;
        if let DiskState::Present { hash, bytes } = state {
            self.put_blob(&mut tx, hash, bytes, &at).await?;
        }
        let inserted = sqlx::query(db::INSERT_FILE)
            .bind(run)
            .bind(abs)
            .bind(resolved.root_str()?)
            .bind(&resolved.rel)
            .bind(state.hash())
            .bind(&at)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        let existed_before = if inserted == 1 {
            state.hash().is_some()
        } else {
            // Another call captured it first; report what that one stored.
            let before: Option<String> = sqlx::query_scalar(db::FILE_BEFORE)
                .bind(run)
                .bind(abs)
                .fetch_one(&mut *tx)
                .await?;
            before.is_some()
        };
        tx.commit().await?;
        Ok(snapshot_result(resolved, inserted == 1, existed_before))
    }

    /// Record what the run has left at `path` (call after each write).
    /// The path must have been snapshotted by this run. The newest step
    /// version of the path (see `snapshot_before_step_write`) gets the same
    /// state: it is the step that just wrote the file.
    pub async fn record_after_write(&self, run_id: RunId, path: &Path) -> UndoResult<()> {
        self.record_after(run_id, path, true).await
    }

    async fn record_after(&self, run_id: RunId, path: &Path, version: bool) -> UndoResult<()> {
        let resolved = self.roots.resolve(path)?;
        let abs = resolved.abs_str()?;
        let state = read_state(&resolved.abs, self.max_file_bytes)?;
        let run = run_id.to_string();
        let at = ts(now());
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let known = sqlx::query(db::FILE_EXISTS)
            .bind(&run)
            .bind(abs)
            .fetch_optional(&mut *tx)
            .await?;
        if known.is_none() {
            return Err(UndoError::NotFound(format!(
                "{} in run {run}",
                resolved.abs.display()
            )));
        }
        let kind = match &state {
            DiskState::Absent => "absent",
            DiskState::Present { hash, bytes } => {
                self.put_blob(&mut tx, hash, bytes, &at).await?;
                "present"
            }
        };
        sqlx::query(db::SET_AFTER)
            .bind(kind)
            .bind(state.hash())
            .bind(&run)
            .bind(abs)
            .execute(&mut *tx)
            .await?;
        if version {
            sqlx::query(db::SET_VERSION_AFTER)
                .bind(kind)
                .bind(state.hash())
                .bind(&run)
                .bind(abs)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Record the current state of every file the run snapshotted (call
    /// when the run ends, so changes made by shell steps are covered too).
    /// Stops at the first error and returns it. Step versions are left as
    /// they are: a later shell step's change is not the write step's.
    pub async fn finish_run(&self, run_id: RunId) -> UndoResult<()> {
        for file in self.files(run_id).await? {
            self.record_after(run_id, &file.path, false).await?;
        }
        Ok(())
    }

    /// Store a blob and its row, inside the caller's write transaction so
    /// retention (which deletes blobs in its own write transaction) cannot
    /// remove it in between.
    pub(crate) async fn put_blob(
        &self,
        tx: &mut Transaction<'static, Sqlite>,
        hash: &str,
        bytes: &[u8],
        at: &str,
    ) -> UndoResult<()> {
        self.store.put(hash, bytes)?;
        let size = i64::try_from(bytes.len())
            .map_err(|_| UndoError::Corrupt("blob size overflows".into()))?;
        sqlx::query(db::INSERT_BLOB)
            .bind(hash)
            .bind(size)
            .bind(at)
            .execute(&mut **tx)
            .await?;
        Ok(())
    }

    async fn check_employee(&self, run: &str, employee: EmployeeId) -> UndoResult<()> {
        let recorded: Option<String> = sqlx::query_scalar(db::RUN_EMPLOYEE)
            .bind(run)
            .fetch_optional(&self.pool)
            .await?;
        match recorded {
            Some(r) if r != employee.to_string() => Err(UndoError::EmployeeMismatch {
                run_id: run.to_string(),
                recorded: r,
                given: employee.to_string(),
            }),
            _ => Ok(()),
        }
    }
}

fn snapshot_result(resolved: &ResolvedPath, first: bool, existed_before: bool) -> Snapshot {
    Snapshot {
        path: resolved.abs.clone(),
        rel_path: resolved.rel.clone(),
        first,
        existed_before,
    }
}

/// Create the run row, or check that it belongs to `employee`.
async fn ensure_run(
    tx: &mut Transaction<'static, Sqlite>,
    run: &str,
    employee: EmployeeId,
    at: &str,
) -> UndoResult<()> {
    let recorded: Option<String> = sqlx::query_scalar(db::RUN_EMPLOYEE)
        .bind(run)
        .fetch_optional(&mut **tx)
        .await?;
    match recorded {
        Some(r) if r != employee.to_string() => Err(UndoError::EmployeeMismatch {
            run_id: run.to_string(),
            recorded: r,
            given: employee.to_string(),
        }),
        Some(_) => Ok(()),
        None => {
            sqlx::query(db::INSERT_RUN)
                .bind(run)
                .bind(employee.to_string())
                .bind(at)
                .execute(&mut **tx)
                .await?;
            Ok(())
        }
    }
}
