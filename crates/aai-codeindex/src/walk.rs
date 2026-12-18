//! The worktree walker: `.gitignore`-aware, never follows links, prunes
//! build output and dependency folders, and reports what it could not read
//! instead of hiding it.

use crate::gitignore::IgnoreStack;
use crate::lang::is_binary_extension;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Directories never entered, whatever `.gitignore` says.
pub const ALWAYS_SKIPPED_DIRS: &[&str] = &[".git", "target", "node_modules"];

/// A candidate file found by the walk (not yet read).
#[derive(Debug, Clone)]
pub struct FoundFile {
    pub abs: PathBuf,
    /// Root-relative, forward slashes.
    pub rel: String,
    pub size: u64,
    /// Modification time in nanoseconds since the Unix epoch (0 if unknown).
    pub mtime_ns: u64,
}

/// Why paths were left out, with counts, for the refresh report.
#[derive(Debug, Clone, Default)]
pub struct WalkReport {
    pub files: Vec<FoundFile>,
    /// Directories or entries that could not be read (root-relative, with the error).
    pub unreadable: Vec<String>,
    pub skipped_binary: usize,
    pub skipped_sensitive: usize,
    pub skipped_large: usize,
    /// True when `max_files` stopped the walk early.
    pub truncated: bool,
}

fn mtime_ns(meta: &std::fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

fn read_ignore_file(path: &Path, rel_dir: &str, report: &mut WalkReport) -> Option<String> {
    match std::fs::read(path) {
        Ok(bytes) => Some(String::from_utf8_lossy(&bytes).into_owned()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            let shown = if rel_dir.is_empty() { "." } else { rel_dir };
            report.unreadable.push(format!(
                "{shown}/{}: {e}",
                path.file_name().unwrap_or_default().to_string_lossy()
            ));
            None
        }
    }
}

/// Walk `root` (an existing directory) in sorted order.
pub fn walk(root: &Path, max_file_bytes: u64, max_files: usize) -> WalkReport {
    let mut report = WalkReport::default();
    let mut ignores = IgnoreStack::new();
    if let Some(text) = read_ignore_file(
        &root.join(".git").join("info").join("exclude"),
        "",
        &mut report,
    ) {
        ignores.add("", &text);
    }
    walk_dir(
        root,
        "",
        &mut ignores,
        max_file_bytes,
        max_files,
        &mut report,
    );
    report
}

fn walk_dir(
    dir: &Path,
    rel_dir: &str,
    ignores: &mut IgnoreStack,
    max_file_bytes: u64,
    max_files: usize,
    report: &mut WalkReport,
) {
    let mark = ignores.len();
    if let Some(text) = read_ignore_file(&dir.join(".gitignore"), rel_dir, report) {
        ignores.add(rel_dir, &text);
    }
    let listing = match std::fs::read_dir(dir) {
        Ok(l) => l,
        Err(e) => {
            report.unreadable.push(format!("{}: {e}", display(rel_dir)));
            ignores.truncate(mark);
            return;
        }
    };
    let mut entries = Vec::new();
    for entry in listing {
        match entry {
            Ok(e) => entries.push(e),
            Err(e) => report.unreadable.push(format!("{}: {e}", display(rel_dir))),
        }
    }
    entries.sort_by_key(|e| e.file_name());

    for entry in entries {
        if report.truncated {
            break;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let rel = if rel_dir.is_empty() {
            name.clone()
        } else {
            format!("{rel_dir}/{name}")
        };
        // symlink_metadata: links are reported as links and never followed.
        let meta = match std::fs::symlink_metadata(entry.path()) {
            Ok(m) => m,
            Err(e) => {
                report.unreadable.push(format!("{rel}: {e}"));
                continue;
            }
        };
        let ft = meta.file_type();
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            if ALWAYS_SKIPPED_DIRS.contains(&name.as_str()) || ignores.is_ignored(&rel, true) {
                continue;
            }
            walk_dir(
                &entry.path(),
                &rel,
                ignores,
                max_file_bytes,
                max_files,
                report,
            );
            continue;
        }
        if !ft.is_file() || ignores.is_ignored(&rel, false) {
            continue;
        }
        if aai_tools::workspace::sensitive_reason(&rel).is_some() {
            report.skipped_sensitive += 1;
            continue;
        }
        if is_binary_extension(&rel) {
            report.skipped_binary += 1;
            continue;
        }
        if meta.len() > max_file_bytes {
            report.skipped_large += 1;
            continue;
        }
        if report.files.len() >= max_files {
            report.truncated = true;
            break;
        }
        report.files.push(FoundFile {
            abs: entry.path(),
            rel,
            size: meta.len(),
            mtime_ns: mtime_ns(&meta),
        });
    }
    ignores.truncate(mark);
}

fn display(rel_dir: &str) -> &str {
    if rel_dir.is_empty() { "." } else { rel_dir }
}
