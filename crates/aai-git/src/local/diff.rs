//! Diff data types and parsers for `--name-status -z`, `--numstat -z` and unified patches.

use crate::error::{GitError, GitResult};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed,
    Copied,
    TypeChanged,
    Unmerged,
}

/// One path changed between two trees.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedFile {
    pub path: String,
    pub old_path: Option<String>,
    pub kind: ChangeKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileStat {
    pub path: String,
    pub old_path: Option<String>,
    pub added: u32,
    pub deleted: u32,
    /// Binary files have no line counts.
    pub binary: bool,
}

/// What to compare.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffTarget {
    /// Unstaged changes (working tree vs index).
    WorkingTree,
    /// Staged changes (index vs HEAD) - what the next commit will contain.
    Staged,
    /// Working tree (staged + unstaged) vs a revision.
    Against(String),
    /// `base...head`: what `head` changed since it diverged from `base`.
    MergeBase { base: String, head: String },
    /// `from..to`: plain tree-to-tree comparison.
    Between { from: String, to: String },
}

#[derive(Debug, Clone)]
pub struct DiffOptions {
    /// Cap on the patch text; beyond it the patch is cut and `patch_truncated` is set.
    pub max_patch_bytes: usize,
    pub context_lines: u32,
    /// Limit to these paths (empty = everything).
    pub paths: Vec<String>,
    /// Skip the patch entirely and return only the stat.
    pub stat_only: bool,
}

impl Default for DiffOptions {
    fn default() -> Self {
        Self {
            max_patch_bytes: 512 * 1024,
            context_lines: 3,
            paths: Vec::new(),
            stat_only: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diff {
    pub stat: Vec<FileStat>,
    pub patch: String,
    /// The patch was cut at the size cap. `stat` is always complete.
    pub patch_truncated: bool,
}

impl Diff {
    pub fn files_changed(&self) -> usize {
        self.stat.len()
    }
    pub fn lines_added(&self) -> u64 {
        self.stat.iter().map(|s| u64::from(s.added)).sum()
    }
    pub fn lines_deleted(&self) -> u64 {
        self.stat.iter().map(|s| u64::from(s.deleted)).sum()
    }
}

pub(crate) fn parse_name_status(out: &str) -> GitResult<Vec<ChangedFile>> {
    let mut files = Vec::new();
    let mut parts = out.split('\0');
    while let Some(code) = parts.next() {
        if code.is_empty() {
            continue;
        }
        let bad = || GitError::Parse(format!("bad name-status record near {code:?}"));
        let kind = match code.chars().next() {
            Some('A') => ChangeKind::Added,
            Some('M') => ChangeKind::Modified,
            Some('D') => ChangeKind::Deleted,
            Some('R') => ChangeKind::Renamed,
            Some('C') => ChangeKind::Copied,
            Some('T') => ChangeKind::TypeChanged,
            Some('U') => ChangeKind::Unmerged,
            _ => return Err(bad()),
        };
        let first = parts.next().ok_or_else(bad)?.to_string();
        if matches!(kind, ChangeKind::Renamed | ChangeKind::Copied) {
            let new = parts.next().ok_or_else(bad)?.to_string();
            files.push(ChangedFile {
                path: new,
                old_path: Some(first),
                kind,
            });
        } else {
            files.push(ChangedFile {
                path: first,
                old_path: None,
                kind,
            });
        }
    }
    Ok(files)
}

pub(crate) fn parse_numstat(out: &str) -> GitResult<Vec<FileStat>> {
    let mut stats = Vec::new();
    let mut parts = out.split('\0');
    while let Some(rec) = parts.next() {
        if rec.is_empty() {
            continue;
        }
        let bad = || GitError::Parse(format!("bad numstat record {rec:?}"));
        let mut f = rec.splitn(3, '\t');
        let (a, d, path) = (
            f.next().ok_or_else(bad)?,
            f.next().ok_or_else(bad)?,
            f.next().ok_or_else(bad)?,
        );
        let binary = a == "-" || d == "-";
        let num = |s: &str| {
            if binary {
                Ok(0)
            } else {
                s.parse::<u32>().map_err(|_| bad())
            }
        };
        let (added, deleted) = (num(a)?, num(d)?);
        if path.is_empty() {
            // Rename: the two paths follow as separate NUL-terminated fields.
            let old = parts.next().ok_or_else(bad)?.to_string();
            let new = parts.next().ok_or_else(bad)?.to_string();
            stats.push(FileStat {
                path: new,
                old_path: Some(old),
                added,
                deleted,
                binary,
            });
        } else {
            stats.push(FileStat {
                path: path.to_string(),
                old_path: None,
                added,
                deleted,
                binary,
            });
        }
    }
    Ok(stats)
}

/// One file of a unified patch, with the lines it adds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchFile {
    pub path: String,
    pub old_path: Option<String>,
    pub kind: ChangeKind,
    pub binary: bool,
    /// `(line number in the new file, text without the leading '+')`.
    pub added_lines: Vec<(u32, String)>,
    pub added: u32,
    pub deleted: u32,
}

fn unquote(path: &str) -> String {
    let p = path.trim_end_matches('\t');
    if !(p.len() >= 2 && p.starts_with('"') && p.ends_with('"')) {
        return p.to_string();
    }
    let mut out = String::new();
    let mut chars = p[1..p.len() - 1].chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

fn strip_side(path: &str, prefix: &str) -> Option<String> {
    let p = unquote(path);
    if p == "/dev/null" {
        return None;
    }
    Some(p.strip_prefix(prefix).map(str::to_string).unwrap_or(p))
}

/// Paths from a `diff --git a/X b/Y` header; exact when X == Y (the common case).
fn header_paths(rest: &str) -> (String, String) {
    if let Some(body) = rest.strip_prefix("a/") {
        if body.len() >= 3 && (body.len() - 3) % 2 == 0 {
            let half = (body.len() - 3) / 2;
            if body.is_char_boundary(half)
                && body[half..].starts_with(" b/")
                && body[..half] == body[half + 3..]
            {
                return (body[..half].to_string(), body[..half].to_string());
            }
        }
        if let Some((a, b)) = body.split_once(" b/") {
            return (unquote(a), unquote(b));
        }
    }
    (rest.to_string(), rest.to_string())
}

/// Parse a unified patch (as produced by `git diff`) into per-file added lines.
///
/// Hunk line counts from the `@@` headers drive the parser, so content lines
/// that happen to look like headers (`+++ x`, `diff --git ...`) are not misread.
pub fn parse_patch(patch: &str) -> Vec<PatchFile> {
    let mut files: Vec<PatchFile> = Vec::new();
    let (mut old_left, mut new_left, mut new_line) = (0u32, 0u32, 0u32);
    for line in patch.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if old_left > 0 || new_left > 0 {
            let Some(file) = files.last_mut() else {
                continue;
            };
            match line.as_bytes().first() {
                Some(b'+') => {
                    file.added_lines.push((new_line, line[1..].to_string()));
                    file.added += 1;
                    new_line += 1;
                    new_left = new_left.saturating_sub(1);
                }
                Some(b'-') => {
                    file.deleted += 1;
                    old_left = old_left.saturating_sub(1);
                }
                Some(b'\\') => {}
                _ => {
                    new_line += 1;
                    old_left = old_left.saturating_sub(1);
                    new_left = new_left.saturating_sub(1);
                }
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("diff --git ") {
            let (old, new) = header_paths(rest);
            let renamed = old != new;
            files.push(PatchFile {
                path: new,
                old_path: renamed.then_some(old),
                kind: ChangeKind::Modified,
                binary: false,
                added_lines: Vec::new(),
                added: 0,
                deleted: 0,
            });
            continue;
        }
        let Some(file) = files.last_mut() else {
            continue;
        };
        if line.starts_with("new file mode") {
            file.kind = ChangeKind::Added;
        } else if line.starts_with("deleted file mode") {
            file.kind = ChangeKind::Deleted;
        } else if let Some(p) = line.strip_prefix("rename from ") {
            file.kind = ChangeKind::Renamed;
            file.old_path = Some(unquote(p));
        } else if let Some(p) = line.strip_prefix("rename to ") {
            file.kind = ChangeKind::Renamed;
            file.path = unquote(p);
        } else if let Some(p) = line.strip_prefix("copy from ") {
            file.kind = ChangeKind::Copied;
            file.old_path = Some(unquote(p));
        } else if let Some(p) = line.strip_prefix("copy to ") {
            file.kind = ChangeKind::Copied;
            file.path = unquote(p);
        } else if line.starts_with("Binary files ") || line.starts_with("GIT binary patch") {
            file.binary = true;
        } else if let Some(p) = line.strip_prefix("+++ ") {
            if let Some(p) = strip_side(p, "b/") {
                file.path = p;
            }
        } else if let Some(p) = line.strip_prefix("--- ") {
            if let (Some(p), ChangeKind::Renamed | ChangeKind::Copied) =
                (strip_side(p, "a/"), file.kind)
            {
                file.old_path = Some(p);
            }
        } else if let Some(h) = line.strip_prefix("@@ -") {
            // @@ -old_start[,old_len] +new_start[,new_len] @@
            let mut it = h.split(' ');
            let old = it.next().unwrap_or_default();
            let new = it.next().unwrap_or_default().trim_start_matches('+');
            let span = |s: &str| -> (u32, u32) {
                let (start, len) = s.split_once(',').unwrap_or((s, "1"));
                (start.parse().unwrap_or(0), len.parse().unwrap_or(1))
            };
            old_left = span(old).1;
            let (start, len) = span(new);
            new_line = start;
            new_left = len;
        }
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_status_handles_renames() {
        let f =
            parse_name_status("M\0src/a.rs\0R100\0old.rs\0new.rs\0A\0with space.txt\0").unwrap();
        assert_eq!(f.len(), 3);
        assert_eq!(
            f[1],
            ChangedFile {
                path: "new.rs".into(),
                old_path: Some("old.rs".into()),
                kind: ChangeKind::Renamed
            }
        );
        assert_eq!(f[2].kind, ChangeKind::Added);
        assert!(parse_name_status("X\0a\0").is_err());
    }

    #[test]
    fn numstat_handles_binary_and_renames() {
        let s =
            parse_numstat("3\t1\tsrc/a.rs\0-\t-\tlogo.png\x000\t0\t\0old.rs\0new.rs\0").unwrap();
        assert_eq!(
            s[0],
            FileStat {
                path: "src/a.rs".into(),
                old_path: None,
                added: 3,
                deleted: 1,
                binary: false
            }
        );
        assert!(s[1].binary);
        assert_eq!(s[2].old_path.as_deref(), Some("old.rs"));
    }

    #[test]
    fn patch_parser_tracks_line_numbers_and_ignores_lookalike_content() {
        let patch = "\
diff --git a/src/lib.rs b/src/lib.rs
index 111..222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,4 @@
 line one
-line two
+line 2
++++ not a header
 line three
@@ -10,0 +12,1 @@ fn ctx()
+tail
diff --git a/new file.txt b/new file.txt
new file mode 100644
--- /dev/null
+++ b/new file.txt
@@ -0,0 +1,2 @@
+a
+b
\\ No newline at end of file
diff --git a/img.png b/img.png
Binary files a/img.png and b/img.png differ
diff --git a/old.rs b/renamed.rs
similarity index 100%
rename from old.rs
rename to renamed.rs
";
        let files = parse_patch(patch);
        assert_eq!(files.len(), 4);
        assert_eq!(files[0].path, "src/lib.rs");
        assert_eq!(
            files[0].added_lines,
            vec![
                (2, "line 2".to_string()),
                (3, "+++ not a header".to_string()),
                (12, "tail".to_string())
            ]
        );
        assert_eq!((files[0].added, files[0].deleted), (3, 1));
        assert_eq!(files[1].path, "new file.txt");
        assert_eq!(files[1].kind, ChangeKind::Added);
        assert_eq!(files[1].added, 2);
        assert!(files[2].binary);
        assert_eq!(files[3].kind, ChangeKind::Renamed);
        assert_eq!(files[3].old_path.as_deref(), Some("old.rs"));
        assert_eq!(files[3].path, "renamed.rs");
    }
}
