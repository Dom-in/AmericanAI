//! What an outside agent changed, for the review of its work. Its files do
//! not pass through the app's own tools, so there are no undo snapshots of
//! them: they are read from the task's work folders with git, and never
//! taken from what the agent says.

use crate::AppCore;
use crate::run_trace::RunTraceStore;
use aai_core::CoreResult;
use aai_core::id::{RunId, TaskId};
use aai_git::local::{ChangeKind as GitKind, DiffOptions, DiffTarget, FileStat};
use aai_git::worktree::WorktreeManager;
use aai_git::{GitResult, ManagedWorktree};
use aai_tools::Workspace;
use aai_undo::{ChangeKind, Diff, RunChanges, sha256_hex};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Git's text of all changes that is read; files beyond it have no text.
const MAX_PATCH_BYTES: usize = 2 * 1024 * 1024;
/// Text sent to the page, for one file and for one item.
const MAX_FILE_TEXT: usize = 32 * 1024;
const MAX_ITEM_TEXT: usize = 256 * 1024;
/// Bytes of new or unshown files that are read to notice a later change.
/// Beyond it their size and time stand in.
const MAX_READ_BYTES: u64 = 64 * 1024 * 1024;
/// Files listed for one item; the rest is reported as left out.
const MAX_FILES: usize = 2000;

/// One changed file of an outside agent's work folder.
pub(super) struct OutsideFile {
    pub(super) run_id: RunId,
    pub(super) path: String,
    /// The former name of a renamed file.
    pub(super) old_path: Option<String>,
    pub(super) kind: ChangeKind,
    pub(super) lines_changed: Option<u64>,
    /// What is shown.
    pub(super) diff: Diff,
    /// Differs as soon as the file's content does.
    pub(super) mark: String,
}

#[derive(Default)]
pub(super) struct Outside {
    pub(super) files: Vec<OutsideFile>,
    /// An outside agent worked, and its files could not all be read.
    pub(super) unknown: bool,
    /// Files too large for the budget, marked only by size and time: a
    /// change that keeps both is not noticed.
    pub(super) by_size: usize,
}

fn no_text(reason: &str) -> Diff {
    Diff::Summary {
        reason: reason.into(),
        before_size: None,
        before_hash: None,
        after_size: None,
        after_hash: None,
    }
}

const BINARY: &str = "binary file";
const TOO_LARGE: &str = "too large to show";
const LEADS_OUT: &str = "leads out of the work folder";
const UNREADABLE: &str = "could not be read";

/// Each file's part of a patch, in git's order. A line of a file always
/// starts with a space, `+`, `-` or `\`, so it is never taken for a header.
fn sections(patch: &str) -> Vec<&str> {
    let mut starts: Vec<usize> = patch
        .match_indices("diff --git ")
        .map(|(i, _)| i)
        .filter(|&i| i == 0 || patch.as_bytes()[i - 1] == b'\n')
        .collect();
    starts.push(patch.len());
    starts.windows(2).map(|w| &patch[w[0]..w[1]]).collect()
}

/// The part of a section below git's own header lines.
fn body(section: &str) -> &str {
    let at = section.find("\n--- ").or_else(|| section.find("\n@@"));
    at.map_or("", |i| &section[i + 1..])
}

/// A file on disk, for its mark: by content, or by size and time once the
/// budget is used up. Links that lead out of the folder are not followed.
struct Disk {
    folder: Workspace,
    left: u64,
    /// Files that lead out of the folder or could not be read, and why.
    refused: Vec<(String, &'static str)>,
    /// Files marked only by their size and time.
    by_size: usize,
}

/// One work folder's files, and what could not be looked at closely.
struct Listed {
    files: Vec<OutsideFile>,
    refused: Vec<(String, &'static str)>,
    by_size: usize,
}

enum OnDisk {
    Content(Vec<u8>),
    /// Not read, because of its size or its kind.
    Seen(String),
    Refused(&'static str),
}

impl Disk {
    fn new(folder: Workspace, left: u64) -> Self {
        Self {
            folder,
            left,
            refused: Vec::new(),
            by_size: 0,
        }
    }

    fn read(&mut self, path: &str) -> OnDisk {
        let seen = self.look(path);
        match &seen {
            OnDisk::Refused(why) => self.refused.push((path.to_owned(), why)),
            OnDisk::Seen(_) => self.by_size += 1,
            OnDisk::Content(_) => {}
        }
        seen
    }

    fn look(&mut self, path: &str) -> OnDisk {
        let Ok(at) = self.folder.resolve(path) else {
            return OnDisk::Refused(LEADS_OUT);
        };
        let about = match std::fs::metadata(at.abs()) {
            Ok(m) => m,
            Err(e) => {
                tracing::warn!(path, error = %e, "a changed file could not be read for the review inbox");
                return OnDisk::Refused(UNREADABLE);
            }
        };
        if !about.is_file() || about.len() > self.left {
            return OnDisk::Seen(format!("{} {:?}", about.len(), about.modified().ok()));
        }
        match std::fs::read(at.abs()) {
            Ok(bytes) => {
                self.left = self.left.saturating_sub(bytes.len() as u64);
                OnDisk::Content(bytes)
            }
            Err(e) => {
                tracing::warn!(path, error = %e, "a changed file could not be read for the review inbox");
                OnDisk::Refused(UNREADABLE)
            }
        }
    }

    fn mark(&mut self, path: &str) -> String {
        match self.read(path) {
            OnDisk::Content(b) => sha256_hex(&b),
            OnDisk::Seen(s) => s,
            OnDisk::Refused(why) => why.into(),
        }
    }

    /// A file git does not track yet: its size in lines, text and mark.
    fn new_file(&mut self, path: &str) -> (Option<u64>, Diff, String) {
        let bytes = match self.read(path) {
            OnDisk::Content(b) => b,
            OnDisk::Seen(s) => return (None, no_text(TOO_LARGE), s),
            OnDisk::Refused(why) => return (None, no_text(why), why.into()),
        };
        let mark = sha256_hex(&bytes);
        let text = match std::str::from_utf8(&bytes) {
            Ok(t) if !t.contains('\0') => t,
            _ => return (None, no_text(BINARY), mark),
        };
        let lines = text.lines().count() as u64;
        if text.len() > MAX_FILE_TEXT {
            return (Some(lines), no_text(TOO_LARGE), mark);
        }
        let mut unified = String::new();
        if !text.is_empty() {
            unified = format!("--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{lines} @@\n");
            for line in text.split_inclusive('\n') {
                unified.push('+');
                unified.push_str(line);
            }
            if !text.ends_with('\n') {
                unified.push_str("\n\\ No newline at end of file\n");
            }
        }
        (Some(lines), Diff::Text { unified }, mark)
    }
}

/// What git says about one work folder.
struct Read {
    stat: Vec<FileStat>,
    kinds: HashMap<String, GitKind>,
    patch: String,
    truncated: bool,
    untracked: Vec<String>,
}

/// Everything since the task's branch left its base, committed or not.
async fn read(manager: &WorktreeManager, w: &ManagedWorktree) -> GitResult<Read> {
    let repo = manager.repo(w);
    let fork = repo
        .merge_base(&w.base_commit, "HEAD")
        .await?
        .unwrap_or_else(|| w.base_commit.clone());
    let since = DiffTarget::Against(fork);
    let kinds = repo.changed_files_in(&since).await?;
    let opts = DiffOptions {
        max_patch_bytes: MAX_PATCH_BYTES,
        ..DiffOptions::default()
    };
    let diff = repo.diff(&since, &opts).await?;
    let status = repo.status().await?;
    Ok(Read {
        stat: diff.stat,
        kinds: kinds.into_iter().map(|f| (f.path, f.kind)).collect(),
        patch: diff.patch,
        truncated: diff.patch_truncated,
        untracked: status.untracked().into_iter().map(str::to_owned).collect(),
    })
}

/// The files of one work folder. Reads the disk.
fn list(run_id: RunId, folder: Workspace, git: Read) -> Listed {
    let mut disk = Disk::new(folder, MAX_READ_BYTES);
    let mut parts = sections(&git.patch);
    if git.truncated {
        // The last one was cut.
        parts.pop();
    } else if parts.len() != git.stat.len() {
        // Not one part per file: no text is better than another file's.
        parts.clear();
    }
    let mut files: Vec<OutsideFile> = Vec::new();
    for (i, stat) in git.stat.into_iter().enumerate() {
        let kind = match git.kinds.get(&stat.path) {
            Some(GitKind::Added | GitKind::Copied) => ChangeKind::Created,
            Some(GitKind::Deleted) => ChangeKind::Deleted,
            _ => ChangeKind::Modified,
        };
        let part = parts.get(i).filter(|_| !stat.binary);
        let mark = match part {
            Some(p) => sha256_hex(p.as_bytes()),
            None if kind == ChangeKind::Deleted => "deleted".into(),
            None => disk.mark(&stat.path),
        };
        let diff = match part.map(|p| body(p)) {
            Some(text) if text.len() <= MAX_FILE_TEXT => Diff::Text {
                unified: text.to_owned(),
            },
            None if stat.binary => no_text(BINARY),
            _ => no_text(TOO_LARGE),
        };
        files.push(OutsideFile {
            run_id,
            path: stat.path,
            old_path: stat.old_path,
            kind,
            lines_changed: (!stat.binary).then(|| u64::from(stat.added) + u64::from(stat.deleted)),
            diff,
            mark,
        });
    }
    for path in git.untracked {
        let (lines_changed, diff, mark) = disk.new_file(&path);
        // Taken out of git's list but still there: changed, not deleted.
        if let Some(f) = files.iter_mut().find(|f| f.path == path) {
            f.kind = ChangeKind::Modified;
            (f.lines_changed, f.diff, f.mark) = (None, no_text(TOO_LARGE), mark);
            continue;
        }
        files.push(OutsideFile {
            run_id,
            path,
            old_path: None,
            kind: ChangeKind::Created,
            lines_changed,
            diff,
            mark,
        });
    }
    Listed {
        files,
        refused: disk.refused,
        by_size: disk.by_size,
    }
}

impl Outside {
    /// Leave the text of files out once the item has enough of it.
    fn limit_text(&mut self) {
        let mut left = MAX_ITEM_TEXT;
        for f in &mut self.files {
            if let Diff::Text { unified } = &f.diff {
                match left.checked_sub(unified.len()) {
                    Some(rest) => left = rest,
                    None => f.diff = no_text(TOO_LARGE),
                }
            }
        }
    }
}

/// Compared without regard to case, separators and the long Windows form.
fn same_place(path: &Path) -> String {
    let p = path.to_string_lossy().replace('\\', "/").to_lowercase();
    p.strip_prefix("//?/").map(str::to_owned).unwrap_or(p)
}

impl AppCore {
    /// The changes in the work folders of `task` when an outside agent
    /// worked on it; empty otherwise. Snapshots of the same files are taken
    /// out of `changes`, so that no file counts twice. What cannot be read
    /// is a problem and makes the files unknown, never "nothing changed".
    pub(super) async fn outside_changes(
        &self,
        task: TaskId,
        changes: &mut [RunChanges],
        problems: &mut Vec<String>,
    ) -> CoreResult<Outside> {
        let mut out = Outside::default();
        let trace = RunTraceStore::new(self.db.clone());
        let Some(run) = trace.last_cli_run(task).await? else {
            return Ok(out);
        };
        let manager = WorktreeManager::new(
            self.db.pool().clone(),
            self.git.cli().clone(),
            self.workspaces_dir(),
        );
        let folders = manager.for_task(task).await?;
        if folders.is_empty() {
            problems.push("the outside agent's files: its work folder is gone".into());
            out.unknown = true;
        }
        let mut places = HashSet::new();
        for w in &folders {
            let files = match read(&manager, w).await {
                Ok(git) => Workspace::new(&w.path)
                    .map(|f| (f, git))
                    .map_err(|e| e.to_string()),
                Err(e) => Err(e.to_string()),
            };
            match files {
                Ok((folder, git)) => {
                    let listed = tokio::task::spawn_blocking(move || list(run, folder, git))
                        .await
                        .map_err(|e| aai_core::CoreError::Internal(e.to_string()))?;
                    for (path, why) in &listed.refused {
                        problems.push(format!("the outside agent's file {path}: {why}"));
                        out.unknown = true;
                    }
                    out.by_size += listed.by_size;
                    let files = listed.files;
                    places.extend(files.iter().map(|f| same_place(&w.path.join(&f.path))));
                    out.files.extend(files);
                }
                Err(e) => {
                    tracing::warn!(%task, error = %e, "an outside agent's files could not be read for the review inbox");
                    problems.push(format!("the outside agent's files: {e}"));
                    out.unknown = true;
                }
            }
        }
        if out.files.len() > MAX_FILES {
            problems.push(format!(
                "the outside agent changed {} files; only the first {MAX_FILES} are listed",
                out.files.len()
            ));
            out.files.truncate(MAX_FILES);
            out.unknown = true;
        }
        for run in changes {
            run.files
                .retain(|f| !places.contains(&same_place(&f.file.path)));
        }
        out.limit_text();
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_patch_is_split_at_its_headers_only() {
        let patch = "diff --git a/x b/x\nindex 1..2 100644\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+diff --git a/z b/z\ndiff --git a/y b/z\nsimilarity index 100%\n";
        let parts = sections(patch);
        assert_eq!(parts.len(), 2, "{parts:?}");
        assert!(body(parts[0]).starts_with("--- a/x\n"));
        assert!(body(parts[0]).ends_with("+diff --git a/z b/z\n"));
        assert_eq!(body(parts[1]), "", "a pure rename has no text");
        assert!(sections("").is_empty());
    }

    #[test]
    fn what_cannot_be_read_closely_is_counted() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("small.txt"), "a\n").unwrap();
        std::fs::write(dir.path().join("big.txt"), "0123456789").unwrap();
        let mut disk = Disk::new(Workspace::new(dir.path()).unwrap(), 5);
        assert!(matches!(disk.read("small.txt"), OnDisk::Content(_)));
        assert!(matches!(disk.read("big.txt"), OnDisk::Seen(_)));
        disk.mark("../outside.txt");
        disk.new_file("gone.txt");
        assert_eq!(disk.by_size, 1);
        assert_eq!(
            disk.refused,
            [
                ("../outside.txt".to_string(), LEADS_OUT),
                ("gone.txt".to_string(), UNREADABLE)
            ]
        );
    }

    #[test]
    fn a_file_is_the_same_in_every_spelling_of_its_path() {
        assert_eq!(
            same_place(Path::new(r"\\?\D:\W\A.txt")),
            same_place(Path::new("d:/w/a.txt"))
        );
    }
}
