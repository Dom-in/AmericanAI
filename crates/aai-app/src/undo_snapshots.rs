//! The gatekeeper's undo snapshots ([`aai_tools::UndoSnapshot`]) over
//! `aai-undo`: before an approved destructive call runs (a recursive delete,
//! `git reset --hard`, `git clean`...), every file it names is captured for
//! the run, so the owner can restore it from the run's changes.
//!
//! Like the fs.* snapshots (`undo_hooks`), each one notes the run's current
//! step (an approved call runs as part of the step it was held at), so a
//! rewind to an earlier step puts these files back too.

use aai_runtime::RunStore;
use aai_tools::{ToolContext, UndoSnapshot};
use async_trait::async_trait;
use std::path::PathBuf;

pub struct UndoSnapshots {
    undo: aai_undo::Undo,
    runs: RunStore,
}

impl UndoSnapshots {
    pub fn new(undo: aai_undo::Undo, runs: RunStore) -> Self {
        Self { undo, runs }
    }
}

#[async_trait]
impl UndoSnapshot for UndoSnapshots {
    async fn capture(&self, ctx: &ToolContext, paths: &[PathBuf]) -> Result<usize, String> {
        let step = match self.runs.get(ctx.run_id).await {
            Ok(run) => Some(run.state.steps),
            Err(e) => {
                tracing::debug!(run = %ctx.run_id, error = %e, "no run for a destructive call; its snapshot notes no step");
                None
            }
        };
        let mut captured = 0;
        for path in paths {
            let snapshot = match step {
                Some(step) => {
                    self.undo
                        .snapshot_before_step_write(ctx.run_id, ctx.employee_id, step, path)
                        .await
                }
                None => {
                    self.undo
                        .snapshot_before_write(ctx.run_id, ctx.employee_id, path)
                        .await
                }
            };
            snapshot.map_err(|e| format!("{}: {e}", path.display()))?;
            captured += 1;
        }
        Ok(captured)
    }
}
