//! Rewinding a run's files to how they were after one of its steps (FG-04).
//!
//! [`Undo::snapshot_before_step_write`] notes which step of the run writes a
//! file (an `undo_versions` row), and [`Undo::record_after_write`] fills in
//! what that step left. From that, the state of every file of the run after
//! step N is known: the last current version at or before N, or the content
//! from before the run when only later (or cut-off) steps wrote the file.
//!
//! [`Undo::rewind_plan`] says what a rewind would do without touching
//! anything; [`Undo::rewind_files`] does it. Files are written back with the
//! same conflict rules as a restore (a file the owner changed after the run
//! is left alone unless `force`), only a human may do it, and every file
//! yields a [`RestoreRecord`]. The versions of the steps after N are kept,
//! marked as archived by the rewind, so the run's later writes start afresh.

use crate::db;
use crate::error::UndoResult;
use crate::restore::{Mode, Target, conflict_reason, require_human};
use crate::store::read_state;
use crate::types::{FileRecord, RestoreOptions, RestoreRecord, Snapshot};
use crate::{Undo, now};
use aai_core::id::{EmployeeId, RunId};
use aai_security::Actor;
use aai_storage::{sqlx, ts};
use serde::Serialize;
use std::path::Path;

/// What a file of the run held after a given step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum StepState {
    Absent,
    Present {
        hash: String,
    },
    /// Not known, so a rewind leaves the file alone; `reason` says why.
    Unknown {
        reason: String,
    },
}

/// What a rewind would do to one file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RewindAction {
    /// Write the content it had after the step.
    Restore,
    /// Delete it: it did not exist after the step.
    Remove,
    /// It already holds its content from after the step.
    Keep,
    /// Its state after the step is not known; left alone.
    Unknown,
}

/// One file of the run in a rewind plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RewindFile {
    pub file: FileRecord,
    pub target: StepState,
    pub action: RewindAction,
    /// Set when the file changed after the run: a rewind without `force`
    /// leaves it alone.
    pub conflict: Option<String>,
}

impl Undo {
    /// [`Undo::snapshot_before_write`], noting that step `step` of the run
    /// writes the file, so the run can later be rewound to any step.
    pub async fn snapshot_before_step_write(
        &self,
        run_id: RunId,
        employee: EmployeeId,
        step: u32,
        path: &Path,
    ) -> UndoResult<Snapshot> {
        let snapshot = self.snapshot_before_write(run_id, employee, path).await?;
        let abs = self.resolve(&snapshot.path)?;
        sqlx::query(db::INSERT_VERSION)
            .bind(run_id.to_string())
            .bind(abs.abs_str()?)
            .bind(i64::from(step))
            .bind(ts(now()))
            .execute(&self.pool)
            .await?;
        Ok(snapshot)
    }

    /// What `file` held after step `step` of its run.
    pub async fn state_after_step(&self, file: &FileRecord, step: u32) -> UndoResult<StepState> {
        let run = file.run_id.to_string();
        let path = self.resolve(&file.path)?;
        let path = path.abs_str()?;
        let version: Option<(i64, String, Option<String>)> = sqlx::query_as(db::VERSION_AT)
            .bind(&run)
            .bind(path)
            .bind(i64::from(step))
            .fetch_optional(&self.pool)
            .await?;
        if let Some((at_step, state, hash)) = version {
            return Ok(match (state.as_str(), hash) {
                ("absent", _) => StepState::Absent,
                ("present", Some(hash)) => StepState::Present { hash },
                _ => StepState::Unknown {
                    reason: format!(
                        "what step {at_step} wrote to this file was never recorded, so its state after step {step} is not known"
                    ),
                },
            });
        }
        let versions: i64 = sqlx::query_scalar(db::ANY_VERSIONS)
            .bind(&run)
            .bind(path)
            .fetch_one(&self.pool)
            .await?;
        if versions == 0 {
            return Ok(StepState::Unknown {
                reason: "this file was changed without its step being recorded, so its state after the step is not known".into(),
            });
        }
        // Written only after the step (or only by steps a rewind cut off):
        // it was as before the run.
        Ok(match &file.before_hash {
            Some(hash) => StepState::Present { hash: hash.clone() },
            None => StepState::Absent,
        })
    }

    /// What rewinding the run's files to after step `step` would do, file by
    /// file. Reads only. A run without snapshots has no files to rewind.
    pub async fn rewind_plan(&self, run_id: RunId, step: u32) -> UndoResult<Vec<RewindFile>> {
        let mut out = Vec::new();
        for file in self.files(run_id).await? {
            let target = self.state_after_step(&file, step).await?;
            let resolved = self.resolve(&file.path)?;
            let current = read_state(&resolved.abs, self.max_file_bytes)?;
            let action = match &target {
                StepState::Unknown { .. } => RewindAction::Unknown,
                StepState::Absent if current.hash().is_none() => RewindAction::Keep,
                StepState::Present { hash } if current.hash() == Some(hash.as_str()) => {
                    RewindAction::Keep
                }
                StepState::Absent => RewindAction::Remove,
                StepState::Present { .. } => RewindAction::Restore,
            };
            let conflict = match action {
                RewindAction::Restore | RewindAction::Remove => {
                    conflict_reason(&file.after, &current).map(str::to_string)
                }
                RewindAction::Keep | RewindAction::Unknown => None,
            };
            out.push(RewindFile {
                file,
                target,
                action,
                conflict,
            });
        }
        Ok(out)
    }

    /// Put every file of the run back as it was after step `step`, and mark
    /// the versions of later steps as archived by `rewind_id`. One record per
    /// file, in path order; a file that fails or is unknown does not stop the
    /// others. A run without snapshots yields no records.
    pub async fn rewind_files(
        &self,
        run_id: RunId,
        step: u32,
        rewind_id: &str,
        actor: &Actor,
        options: RestoreOptions,
    ) -> UndoResult<Vec<RestoreRecord>> {
        require_human(actor)?;
        let files = self.files(run_id).await?;
        if files.is_empty() {
            return Ok(Vec::new());
        }
        let run = self.run(run_id).await?;
        let label = format!("after step {step}");
        let mut out = Vec::new();
        for file in files {
            let target = match self.state_after_step(&file, step).await {
                Ok(StepState::Present { hash }) => Target::Content(hash),
                Ok(StepState::Absent) => Target::Absent,
                Ok(StepState::Unknown { reason }) => Target::Unknown(reason),
                Err(e) => Target::Unknown(e.to_string()),
            };
            let mode = Mode::Rewind {
                label: label.clone(),
            };
            out.push(
                self.restore_one(&run, file, target, mode, actor, options)
                    .await?,
            );
        }
        sqlx::query(db::ARCHIVE_VERSIONS)
            .bind(rewind_id)
            .bind(run_id.to_string())
            .bind(i64::from(step))
            .execute(&self.pool)
            .await?;
        Ok(out)
    }
}
