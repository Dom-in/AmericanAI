//! The gatekeeper's undo snapshots ([`aai_tools::UndoSnapshot`]) over
//! `aai-undo`: before an approved destructive call runs (a recursive delete,
//! `git reset --hard`, `git clean`...), every file it names is captured for
//! the run, so the owner can restore it from the run's changes.

use aai_tools::{ToolContext, UndoSnapshot};
use async_trait::async_trait;
use std::path::PathBuf;

pub struct UndoSnapshots {
    undo: aai_undo::Undo,
}

impl UndoSnapshots {
    pub fn new(undo: aai_undo::Undo) -> Self {
        Self { undo }
    }
}

#[async_trait]
impl UndoSnapshot for UndoSnapshots {
    async fn capture(&self, ctx: &ToolContext, paths: &[PathBuf]) -> Result<usize, String> {
        let mut captured = 0;
        for path in paths {
            self.undo
                .snapshot_before_write(ctx.run_id, ctx.employee_id, path)
                .await
                .map_err(|e| format!("{}: {e}", path.display()))?;
            captured += 1;
        }
        Ok(captured)
    }
}
