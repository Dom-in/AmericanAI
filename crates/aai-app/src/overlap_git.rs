//! The files a `git.commit` or `git.push` of a task would record or publish,
//! for the lease check in [`crate::overlap_tools::LeaseTools`] (FG-10).
//!
//! Files a run changes with `shell.run` or a build are not seen when they
//! are written. They are seen when the task commits them with `git.commit`,
//! and again when it pushes them with `git.push`: both are app-run git
//! writes in the task's own managed worktrees (`worktrees/<repo>/<branch>/`),
//! whose repository-relative paths are exactly what leases compare. A
//! commit or push made by a shell command is still not seen.

use aai_core::id::{EmployeeId, TaskId};
use aai_git::WorktreeManager;
use aai_git::local::Status;
use aai_git::worktree::{ManagedWorktree, WorktreeStatus};
use serde_json::Value;

/// A git write the lease check covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GitWrite {
    /// Records changes in the task's worktree.
    Commit,
    /// Publishes the task's branch.
    Push,
}

impl GitWrite {
    pub(crate) fn of(tool_id: &str) -> Option<Self> {
        match tool_id {
            "git.commit" => Some(Self::Commit),
            "git.push" => Some(Self::Push),
            _ => None,
        }
    }
}

/// What a commit with these arguments records, from the worktree's status:
/// with `all`, every change; with `paths`, those paths and what is staged;
/// otherwise what is staged. Renames count both names.
pub(crate) fn commit_files(status: &Status, arguments: &Value) -> Vec<String> {
    let all = arguments
        .get("all")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut out: Vec<String> = Vec::new();
    for e in &status.entries {
        if e.kind == aai_git::local::EntryKind::Ignored {
            continue;
        }
        if all || e.is_staged() {
            out.push(e.path.clone());
            out.extend(e.orig_path.clone());
        }
    }
    if !all && let Some(paths) = arguments.get("paths").and_then(Value::as_array) {
        out.extend(
            paths
                .iter()
                .filter_map(Value::as_str)
                .map(|p| p.trim().trim_start_matches("./").replace('\\', "/"))
                .filter(|p| !p.is_empty()),
        );
    }
    out.sort();
    out.dedup();
    out
}

/// The task's active worktrees of this employee.
async fn task_worktrees(
    worktrees: &WorktreeManager,
    task: TaskId,
    employee: EmployeeId,
) -> Vec<ManagedWorktree> {
    match worktrees.for_task(task).await {
        Ok(list) => list
            .into_iter()
            .filter(|w| w.status == WorktreeStatus::Active && w.employee_id == Some(employee))
            .collect(),
        Err(e) => {
            tracing::warn!(task = %task, error = %e, "could not list a task's worktrees; its git write is not lease-checked");
            Vec::new()
        }
    }
}

/// The repository-relative files the git write would record (commit) or
/// publish (push: everything the branch changed since it forked). Empty when
/// the task has no worktree or git cannot tell; the git tool then reports
/// its own error, or the write is checked by the layers underneath only.
pub(crate) async fn files_of(
    worktrees: &WorktreeManager,
    task: TaskId,
    employee: EmployeeId,
    write: GitWrite,
    arguments: &Value,
) -> Vec<String> {
    let mut out = Vec::new();
    for w in task_worktrees(worktrees, task, employee).await {
        let found = match write {
            GitWrite::Commit => worktrees
                .repo(&w)
                .status()
                .await
                .map(|s| commit_files(&s, arguments)),
            GitWrite::Push => worktrees.changed_paths(&w).await,
        };
        match found {
            Ok(files) => out.extend(files),
            Err(e) => {
                tracing::warn!(task = %task, worktree = %w.path.display(), error = %e, "could not read a worktree's changes for the lease check");
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_commit_records_what_its_arguments_stage() {
        // Staged a.rs, modified b.rs (unstaged), untracked c.rs, renamed old.rs -> new.rs (staged).
        let raw = "# branch.oid abc\0# branch.head feat\0\
                   1 M. N... 100644 100644 100644 1 2 a.rs\0\
                   1 .M N... 100644 100644 100644 1 2 b.rs\0\
                   2 R. N... 100644 100644 100644 1 2 R100 new.rs\0old.rs\0\
                   ? c.rs\0";
        let status = aai_git::local::parse_porcelain_v2(raw).unwrap();
        assert_eq!(
            commit_files(&status, &json!({"message": "m"})),
            ["a.rs", "new.rs", "old.rs"]
        );
        assert_eq!(
            commit_files(&status, &json!({"message": "m", "paths": ["./b.rs"]})),
            ["a.rs", "b.rs", "new.rs", "old.rs"]
        );
        assert_eq!(
            commit_files(&status, &json!({"message": "m", "all": true})),
            ["a.rs", "b.rs", "c.rs", "new.rs", "old.rs"]
        );
        assert_eq!(GitWrite::of("git.commit"), Some(GitWrite::Commit));
        assert_eq!(GitWrite::of("git.push"), Some(GitWrite::Push));
        assert_eq!(GitWrite::of("git.status"), None);
    }
}

#[cfg(test)]
#[path = "overlap_git_tests.rs"]
mod flow_tests;
