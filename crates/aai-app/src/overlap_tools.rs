//! File leases checked on every write while runs are going (FG-10).
//!
//! [`LeaseTools`] wraps the run tool executor, outside the undo layer. Before
//! `fs.write`, `fs.edit`, `fs.delete` or `fs.move` runs for a task, the files
//! it would change (the same targets the undo layer snapshots) are checked
//! against the leases of the company's other tasks:
//!
//! * a delete or move of a file another task holds is never run, whatever
//!   the company setting: one task must not delete or move away another's work;
//! * a write or edit of such a file is held (not run, with a message naming
//!   the other task) in [`OverlapMode::Serialize`], and runs with a warning
//!   in [`OverlapMode::Warn`].
//!
//! After a write that ran, the files are leased to the task as `written`.
//! Coordination only: a call this layer lets through still goes through
//! every permission and approval check underneath. Not covered: files
//! changed by `shell.run`, build or git tools (as with undo), and calls a
//! person approved later, which run through `invoke_approved_guarded`.

use crate::overlap::{OverlapKind, OverlapNotice, repo_relative};
use crate::undo_hooks::UndoGuard;
use aai_core::id::TaskId;
use aai_core::{Event, EventKind, OverlapMode};
use aai_gateway::ToolSpec;
use aai_runtime::{ApprovalResolution, Run, ToolEffect, ToolExecutor, ToolOutput};
use aai_tasks::overlap::Lease;
use aai_tools::Workspace;
use async_trait::async_trait;
use serde_json::json;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

/// What the lease check needs from the application. Built before the
/// engine, so it holds the parts, not the `AppCore`.
#[derive(Clone)]
pub struct LeaseContext {
    pub db: aai_storage::Db,
    pub org: aai_org::OrgService,
    pub tasks: aai_tasks::TaskService,
    pub bus: aai_core::EventBus,
    pub(crate) overlap: crate::overlap::OverlapState,
}

impl LeaseContext {
    fn leases(&self) -> aai_tasks::overlap::WorkLeases {
        aai_tasks::overlap::WorkLeases::new(&self.db)
    }

    async fn mode(&self, company: aai_core::id::CompanyId) -> OverlapMode {
        match self.org.get_company(company).await {
            Ok(c) => c.policy.parallel_overlap,
            // Unknown setting: the safer default.
            Err(_) => OverlapMode::Serialize,
        }
    }
}

/// The run tool executor with lease checks before file writes.
pub struct LeaseTools {
    inner: Arc<dyn ToolExecutor>,
    guard: UndoGuard,
    workspaces: PathBuf,
    registry: Arc<aai_tools::ToolRegistry>,
    ctx: LeaseContext,
}

impl LeaseTools {
    pub fn new(
        inner: Arc<dyn ToolExecutor>,
        guard: UndoGuard,
        workspaces: PathBuf,
        registry: Arc<aai_tools::ToolRegistry>,
        ctx: LeaseContext,
    ) -> Self {
        Self {
            inner,
            guard,
            workspaces,
            registry,
            ctx,
        }
    }
}

/// What to do with a write that touches files another task holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WriteVerdict {
    Run,
    Warn,
    Hold,
    Refuse,
}

/// The rule, apart from any I/O.
pub(crate) fn verdict(tool_id: &str, held_by_others: bool, mode: OverlapMode) -> WriteVerdict {
    match (held_by_others, tool_id, mode) {
        (false, _, _) => WriteVerdict::Run,
        (true, "fs.delete" | "fs.move", _) => WriteVerdict::Refuse,
        (true, _, OverlapMode::Serialize) => WriteVerdict::Hold,
        (true, _, OverlapMode::Warn) => WriteVerdict::Warn,
    }
}

/// "a.rs, b.rs (task "X")" per holding task.
async fn describe(
    core: &LeaseContext,
    holders: &[Lease],
) -> (String, BTreeMap<TaskId, (String, Vec<String>)>) {
    let mut by_task: BTreeMap<TaskId, (String, Vec<String>)> = BTreeMap::new();
    for l in holders {
        let entry = by_task
            .entry(l.task)
            .or_insert_with(|| (String::new(), Vec::new()));
        if !entry.1.contains(&l.path) {
            entry.1.push(l.path.clone());
        }
    }
    for (task, entry) in by_task.iter_mut() {
        entry.0 = core
            .tasks
            .get_task(*task)
            .await
            .map_or_else(|_| "another task".to_string(), |t| t.title);
    }
    let text = by_task
        .values()
        .map(|(title, files)| format!("{} (task \"{title}\")", files.join(", ")))
        .collect::<Vec<_>>()
        .join("; ");
    (text, by_task)
}

#[async_trait]
impl ToolExecutor for LeaseTools {
    fn specs(&self, run: &Run) -> Vec<ToolSpec> {
        self.inner.specs(run)
    }

    fn effect(&self, tool: &str) -> ToolEffect {
        self.inner.effect(tool)
    }

    async fn execute(&self, run: &Run, tool: &str, arguments: &serde_json::Value) -> ToolOutput {
        let core = &self.ctx;
        let (Some(task), Some(company)) = (run.task_id, run.company_id) else {
            return self.inner.execute(run, tool, arguments).await;
        };
        if !self.guard.guards(tool) {
            return self.inner.execute(run, tool, arguments).await;
        }
        let root = aai_workforce::company_workspace(&self.workspaces, Some(company));
        // Anything that does not resolve is refused by the layers underneath.
        let files: Vec<String> = match Workspace::new(&root) {
            Ok(ws) => self
                .guard
                .targets(&ws, tool, arguments)
                .unwrap_or_default()
                .iter()
                .filter_map(|p| ws.relative(p))
                .map(|rel| repo_relative(&rel))
                .collect(),
            Err(_) => Vec::new(),
        };
        if files.is_empty() {
            return self.inner.execute(run, tool, arguments).await;
        }
        let now = aai_core::now();
        let holders = match core.leases().holders(company, task, &files, now).await {
            Ok(h) => h,
            Err(e) => {
                tracing::warn!(task = %task, error = %e, "could not read file leases; the write is checked by the layers underneath only");
                Vec::new()
            }
        };
        let mode = core.mode(company).await;
        let tool_id = self
            .registry
            .get(tool)
            .map_or_else(|| tool.to_string(), |t| t.descriptor().id.clone());
        let decision = verdict(&tool_id, !holders.is_empty(), mode);
        let mut warning = None;
        if decision != WriteVerdict::Run {
            let (text, by_task) = describe(core, &holders).await;
            let (kind, message) = match decision {
                WriteVerdict::Refuse => (
                    OverlapKind::DeleteRefused,
                    format!(
                        "ERROR [lease_held]: NOT RUN: {text} is being worked on by another task. A task never deletes or moves another task's files. Leave them, or ask your manager."
                    ),
                ),
                WriteVerdict::Hold => (
                    OverlapKind::WriteHeld,
                    format!(
                        "ERROR [lease_held]: NOT RUN: {text} is being changed by another task right now. Work on other files first and try again later, or ask your manager; do not overwrite or revert its changes."
                    ),
                ),
                _ => (
                    OverlapKind::WriteWarned,
                    format!(
                        "WARNING [lease_overlap]: {text} is also being changed by another task. Your change was made; check that it does not undo theirs."
                    ),
                ),
            };
            for (other, (title, shared)) in &by_task {
                core.overlap.add(OverlapNotice {
                    company_id: company,
                    task_id: task,
                    other_task_id: *other,
                    other_title: title.clone(),
                    kind,
                    files: shared.clone(),
                    modules: Vec::new(),
                    reason: message.clone(),
                    at: now,
                });
            }
            core.bus.publish(Event::new(
                EventKind::TaskUpdated,
                format!("File overlap: {text}"),
                json!({"task_id": task, "company_id": company, "run_id": run.id,
                       "change": "overlap_write", "tool": tool_id, "files": files}),
            ));
            if decision != WriteVerdict::Warn {
                return ToolOutput::error(message);
            }
            warning = Some(message);
        }
        let mut out = self.inner.execute(run, tool, arguments).await;
        if !out.is_error && out.held_for_approval.is_none() && !out.cancelled {
            if let Err(e) = core
                .leases()
                .lease_written(company, task, Some(run.id), &files, aai_core::now())
                .await
            {
                tracing::warn!(task = %task, error = %e, "could not lease the files a run wrote");
            }
            if let Some(w) = warning {
                out.content = format!("{w}\n{}", out.content);
            }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deletes_of_held_files_are_always_refused_and_writes_follow_the_setting() {
        use WriteVerdict::*;
        for mode in [OverlapMode::Serialize, OverlapMode::Warn] {
            assert_eq!(verdict("fs.delete", true, mode), Refuse);
            assert_eq!(verdict("fs.move", true, mode), Refuse);
            assert_eq!(verdict("fs.write", false, mode), Run);
            assert_eq!(verdict("fs.delete", false, mode), Run);
        }
        assert_eq!(verdict("fs.write", true, OverlapMode::Serialize), Hold);
        assert_eq!(verdict("fs.edit", true, OverlapMode::Warn), Warn);
    }
}
