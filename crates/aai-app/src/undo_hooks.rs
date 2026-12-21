//! Undo snapshots before file writes (aai-undo README, "Wiring notes").
//!
//! [`UndoTools`] wraps the run tool executor: before `fs.write`, `fs.edit`,
//! `fs.delete` or `fs.move` touches anything, every file it may change is
//! snapshotted (both ends of a move; every file under a deleted or moved
//! folder). If a snapshot cannot be taken the call is refused: no snapshot,
//! no write. After the call the result on disk is recorded. Calls a person
//! approves later go through [`AppCore::invoke_approved_guarded`].
//!
//! Paths are resolved with the same `Workspace::resolve` the tools use. A
//! path that does not resolve is left to the tool, which rejects it with the
//! same resolver, so nothing is written there either.
//!
//! Each snapshot notes the run's step, so a run can be rewound to any step
//! ([`crate::rewind`]).
//!
//! Not covered (by design of this layer): files changed by `shell.run`,
//! `cargo.*` or git tools. [`UndoFinish`] calls `Undo::finish_run` when an
//! activation ends, recording the final state of every snapshotted file.

use crate::AppCore;
use aai_core::id::{EmployeeId, RunId};
use aai_core::{CoreError, CoreResult};
use aai_gateway::ToolSpec;
use aai_runtime::{ApprovalResolution, Run, ToolEffect, ToolExecutor, ToolOutput};
use aai_tools::{ApprovalRequest, ToolContext, ToolRegistry, ToolResult, Workspace};
use aai_workforce::CompanyFolders;
use async_trait::async_trait;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Most files one call may change and still be undoable (a folder delete or
/// move). A larger change is refused rather than made without a way back.
pub const MAX_FILES_PER_CALL: usize = 2000;

/// Snapshots the files a write tool call is about to change.
#[derive(Clone)]
pub struct UndoGuard {
    undo: aai_undo::Undo,
    registry: Arc<ToolRegistry>,
}

impl UndoGuard {
    pub fn new(undo: aai_undo::Undo, registry: Arc<ToolRegistry>) -> Self {
        Self { undo, registry }
    }

    /// The registry id (`fs.write`) of a tool named either way (`fs_write`).
    fn tool_id(&self, tool: &str) -> String {
        self.registry
            .get(tool)
            .map_or_else(|| tool.to_string(), |t| t.descriptor().id.clone())
    }

    /// Whether this guard snapshots for `tool`.
    pub fn guards(&self, tool: &str) -> bool {
        matches!(
            self.tool_id(tool).as_str(),
            "fs.write" | "fs.edit" | "fs.delete" | "fs.move"
        )
    }

    /// Every absolute path the call may change.
    pub fn targets(
        &self,
        workspace: &Workspace,
        tool: &str,
        args: &serde_json::Value,
    ) -> Result<Vec<PathBuf>, String> {
        let resolve = |key: &str| {
            args.get(key)
                .and_then(|v| v.as_str())
                .and_then(|p| workspace.resolve(p).ok())
                .map(|r| r.abs().to_path_buf())
        };
        let mut out = Vec::new();
        match self.tool_id(tool).as_str() {
            "fs.write" | "fs.edit" => out.extend(resolve("path")),
            "fs.delete" => {
                if let Some(p) = resolve("path") {
                    files_under(&p, &p, &mut out)?;
                }
            }
            "fs.move" => {
                if let (Some(from), Some(to)) = (resolve("from"), resolve("to")) {
                    let mut moved = Vec::new();
                    files_under(&from, &from, &mut moved)?;
                    for f in moved {
                        let rel = f.strip_prefix(&from).unwrap_or(Path::new(""));
                        out.push(if rel.as_os_str().is_empty() {
                            to.clone()
                        } else {
                            to.join(rel)
                        });
                        out.push(f);
                    }
                }
            }
            _ => {}
        }
        out.sort();
        out.dedup();
        if out.len() > MAX_FILES_PER_CALL {
            return Err(format!(
                "this change touches more than {MAX_FILES_PER_CALL} files, too many to keep an undo copy of"
            ));
        }
        Ok(out)
    }

    /// Snapshot every target, noting that step `step` of the run writes it
    /// (`None`: the step is not known, so a rewind leaves these files alone).
    /// `Err` means the call must not run.
    pub async fn before(
        &self,
        run: RunId,
        employee: EmployeeId,
        step: Option<u32>,
        workspace: &Workspace,
        tool: &str,
        args: &serde_json::Value,
    ) -> Result<Vec<PathBuf>, String> {
        if !self.guards(tool) {
            return Ok(Vec::new());
        }
        let targets = self.targets(workspace, tool, args)?;
        for path in &targets {
            let snapshot = match step {
                Some(step) => {
                    self.undo
                        .snapshot_before_step_write(run, employee, step, path)
                        .await
                }
                None => self.undo.snapshot_before_write(run, employee, path).await,
            };
            snapshot.map_err(|e| {
                format!(
                    "no undo copy of {} could be kept ({e}), so it was not changed",
                    path.display()
                )
            })?;
        }
        Ok(targets)
    }

    /// Record what is on disk now for each snapshotted path. Failures are
    /// logged: the change has happened; `finish_run` tries again at run end.
    pub async fn after(&self, run: RunId, paths: &[PathBuf]) {
        for path in paths {
            if let Err(e) = self.undo.record_after_write(run, path).await {
                tracing::warn!(%run, path = %path.display(), error = %e, "could not record a file's state after a write");
            }
        }
    }
}

/// Regular files at or under `path` (not following links). A missing path
/// is itself the one target (a file about to be created).
fn files_under(root: &Path, path: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(_) => {
            out.push(path.to_path_buf());
            return Ok(());
        }
    };
    if !meta.is_dir() {
        out.push(path.to_path_buf());
        return Ok(());
    }
    let entries = std::fs::read_dir(path)
        .map_err(|e| format!("could not list {} for an undo copy: {e}", path.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("could not list {}: {e}", root.display()))?;
        files_under(root, &entry.path(), out)?;
        if out.len() > MAX_FILES_PER_CALL {
            return Err(format!(
                "{} holds more than {MAX_FILES_PER_CALL} files, too many to keep an undo copy of",
                root.display()
            ));
        }
    }
    Ok(())
}

/// The run tool executor with undo snapshots before every file write.
pub struct UndoTools {
    inner: Arc<dyn ToolExecutor>,
    guard: UndoGuard,
    folders: CompanyFolders,
}

impl UndoTools {
    pub fn new(inner: Arc<dyn ToolExecutor>, guard: UndoGuard, folders: CompanyFolders) -> Self {
        Self {
            inner,
            guard,
            folders,
        }
    }
}

#[async_trait]
impl ToolExecutor for UndoTools {
    fn specs(&self, run: &Run) -> Vec<ToolSpec> {
        self.inner.specs(run)
    }

    fn effect(&self, tool: &str) -> ToolEffect {
        self.inner.effect(tool)
    }

    async fn execute(&self, run: &Run, tool: &str, arguments: &serde_json::Value) -> ToolOutput {
        if !self.guard.guards(tool) {
            return self.inner.execute(run, tool, arguments).await;
        }
        let root = self.folders.of(run.company_id);
        let workspace = match Workspace::new(&root) {
            Ok(w) => w,
            Err(e) => {
                return ToolOutput::error(format!(
                    "ERROR [undo_unavailable]: NOT RUN: the workspace could not be opened for an undo copy: {e}"
                ));
            }
        };
        let paths = match self
            .guard
            .before(
                run.id,
                run.employee_id,
                Some(run.state.steps),
                &workspace,
                tool,
                arguments,
            )
            .await
        {
            Ok(p) => p,
            Err(why) => {
                return ToolOutput::error(format!("ERROR [undo_unavailable]: NOT RUN: {why}"));
            }
        };
        let out = self.inner.execute(run, tool, arguments).await;
        // Held for a person: nothing ran yet; the approved call records it.
        if out.held_for_approval.is_none() {
            self.guard.after(run.id, &paths).await;
        }
        out
    }

    async fn approval_resolution(
        &self,
        run: &Run,
        approval_id: &str,
    ) -> Option<ApprovalResolution> {
        self.inner.approval_resolution(run, approval_id).await
    }
}

impl AppCore {
    /// Snapshots before file writes, over this app's tool registry.
    pub fn undo_guard(&self) -> UndoGuard {
        UndoGuard::new(self.undo.clone(), self.tools.clone())
    }

    /// Run an approved call exactly once, with undo snapshots of the files it
    /// changes. Refused (nothing runs) when a snapshot cannot be taken.
    pub(crate) async fn invoke_approved_guarded(
        &self,
        ctx: &ToolContext,
        request: &ApprovalRequest,
    ) -> CoreResult<ToolResult> {
        let guard = self.undo_guard();
        // The call was held at the run's current step; it runs as part of it.
        let step = match self.engine.store().get(ctx.run_id).await {
            Ok(run) => Some(run.state.steps),
            Err(e) => {
                tracing::debug!(run = %ctx.run_id, error = %e, "no run for an approved call; its snapshot notes no step");
                None
            }
        };
        let paths = guard
            .before(
                ctx.run_id,
                ctx.employee_id,
                step,
                &ctx.workspace,
                &request.tool,
                &request.arguments,
            )
            .await
            .map_err(|why| CoreError::Conflict(format!("the approved call was not run: {why}")))?;
        let result = self.tools.invoke_approved(ctx, request.id).await;
        guard.after(ctx.run_id, &paths).await;
        Ok(result)
    }
}

/// Wraps the dispatcher's preparer chain: when an activation ends, records
/// the final state of every file the run snapshotted (changes a shell step
/// made after a snapshot included).
pub struct UndoFinish {
    inner: Arc<dyn aai_workforce::RunPreparer>,
    undo: aai_undo::Undo,
}

impl UndoFinish {
    pub fn new(inner: Arc<dyn aai_workforce::RunPreparer>, undo: aai_undo::Undo) -> Self {
        Self { inner, undo }
    }
}

#[async_trait]
impl aai_workforce::RunPreparer for UndoFinish {
    async fn prepare(&self, run: &Run) -> CoreResult<()> {
        self.inner.prepare(run).await
    }

    async fn finished(&self, run: &Run) {
        self.inner.finished(run).await;
        if let Err(e) = self.undo.finish_run(run.id).await {
            tracing::warn!(run = %run.id, error = %e, "could not record the final state of the run's files");
        }
    }
}
