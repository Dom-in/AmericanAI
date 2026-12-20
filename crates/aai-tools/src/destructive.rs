//! Destructive calls: what a tool reports about them, and the undo snapshot
//! the gatekeeper takes before one runs.
//!
//! A tool says a call is destructive through [`crate::Tool::destructive`]
//! (`shell.run` asks the destructive-command guard in its shell policy,
//! `fs.delete` reports recursive deletes). The gatekeeper then always holds
//! the call for a person's one-time approval: a standing or run grant never
//! covers it, and an approval policy that would let it run unattended is
//! overruled. When the approved call runs, the files it would touch are
//! first captured through [`UndoSnapshot`], which the application implements
//! with `aai-undo`. `aai-tools` does not depend on that crate.

use crate::context::ToolContext;
use async_trait::async_trait;
use std::path::{Path, PathBuf};

/// Most files one destructive call may touch and still be snapshotted. A
/// larger change is still offered for approval, with the card saying that
/// no snapshot will be taken.
pub const MAX_SNAPSHOT_FILES: usize = 2000;

/// What a destructive call would destroy, for the approval card and the
/// snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Destructive {
    /// One line per destructive command found, plain language.
    pub summary: Vec<String>,
    /// Files to capture before the call runs (absolute, inside the workspace).
    pub snapshot: Vec<PathBuf>,
    /// Why some or all of it cannot be captured, if so.
    pub snapshot_gaps: Vec<String>,
}

impl Destructive {
    /// The text shown on the approval card.
    pub fn card_text(&self) -> String {
        let mut text = format!(
            "Destructive action: {}. It always needs a person's approval; standing approvals do not apply.",
            self.summary.join("; ")
        );
        if !self.snapshot.is_empty() {
            text.push_str(&format!(
                " {} file(s) will be snapshotted first so they can be restored.",
                self.snapshot.len()
            ));
        }
        if !self.snapshot_gaps.is_empty() {
            text.push_str(&format!(
                " Not undoable: {}.",
                self.snapshot_gaps.join("; ")
            ));
        }
        text
    }

    /// Add `path` (a file or a whole folder) to the snapshot, as far as the
    /// cap allows. `label` names it in a gap note.
    pub fn capture(&mut self, workspace_root: &Path, path: &Path, label: &str) {
        if !path.starts_with(workspace_root) {
            self.snapshot_gaps
                .push(format!("`{label}` is outside the workspace"));
            return;
        }
        let mut files = Vec::new();
        if !collect_files(path, &mut files) {
            self.snapshot_gaps.push(format!(
                "`{label}` holds more than {MAX_SNAPSHOT_FILES} files, too many to snapshot"
            ));
            return;
        }
        for f in files {
            if self.snapshot.len() >= MAX_SNAPSHOT_FILES {
                self.snapshot_gaps.push(format!(
                    "more than {MAX_SNAPSHOT_FILES} files in all, too many to snapshot"
                ));
                self.snapshot.clear();
                return;
            }
            if !self.snapshot.contains(&f) {
                self.snapshot.push(f);
            }
        }
    }
}

/// Every file under `path` (or `path` itself), skipping `.git`. Returns
/// false when there are more than [`MAX_SNAPSHOT_FILES`]. A path that does
/// not exist contributes nothing.
fn collect_files(path: &Path, out: &mut Vec<PathBuf>) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return true;
    };
    if !meta.is_dir() {
        out.push(path.to_path_buf());
        return out.len() <= MAX_SNAPSHOT_FILES;
    }
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.file_name().is_some_and(|n| n == ".git") {
                continue;
            }
            match entry.file_type() {
                // A link is captured as itself, never followed out of the tree.
                Ok(t) if t.is_dir() => stack.push(p),
                Ok(_) => out.push(p),
                Err(_) => {}
            }
            if out.len() > MAX_SNAPSHOT_FILES {
                return false;
            }
        }
    }
    true
}

/// Expand a simple wildcard target (`*.log`, `src/*.tmp`) in its folder.
/// Only the last path segment may hold wildcards.
pub(crate) fn expand_glob(base: &Path, pattern: &str) -> Vec<PathBuf> {
    let full = base.join(pattern);
    let (Some(dir), Some(name)) = (full.parent(), full.file_name().and_then(|n| n.to_str())) else {
        return Vec::new();
    };
    let mut re = String::from("(?i)^");
    for c in name.chars() {
        match c {
            '*' => re.push_str(".*"),
            '?' => re.push('.'),
            c => re.push_str(&regex::escape(&c.to_string())),
        }
    }
    re.push('$');
    let (Ok(re), Ok(entries)) = (regex::Regex::new(&re), std::fs::read_dir(dir)) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(|n| re.is_match(n)))
        .map(|e| e.path())
        .collect()
}

/// Takes undo snapshots before a destructive call runs. Implemented by the
/// application over `aai-undo`.
#[async_trait]
pub trait UndoSnapshot: Send + Sync {
    /// Capture `paths` as they are now, for `ctx.run_id`. Returns how many
    /// were captured. An error means the call must not run.
    async fn capture(&self, ctx: &ToolContext, paths: &[PathBuf]) -> Result<usize, String>;
}
