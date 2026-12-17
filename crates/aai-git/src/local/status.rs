//! `git status --porcelain=v2 --branch -z` parser.

use crate::error::{GitError, GitResult};
use serde::{Deserialize, Serialize};

/// State of a path on one side (index or working tree).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileState {
    Unmodified,
    Modified,
    TypeChanged,
    Added,
    Deleted,
    Renamed,
    Copied,
    /// Unmerged, both sides touched it.
    UpdatedButUnmerged,
}

impl FileState {
    fn from_char(c: char) -> GitResult<Self> {
        Ok(match c {
            '.' => Self::Unmodified,
            'M' => Self::Modified,
            'T' => Self::TypeChanged,
            'A' => Self::Added,
            'D' => Self::Deleted,
            'R' => Self::Renamed,
            'C' => Self::Copied,
            'U' => Self::UpdatedButUnmerged,
            other => return Err(GitError::Parse(format!("unknown status code {other:?}"))),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    Tracked,
    Renamed,
    /// Merge conflict.
    Unmerged,
    Untracked,
    Ignored,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusEntry {
    pub kind: EntryKind,
    /// Path relative to the repository root, forward slashes.
    pub path: String,
    /// Previous path for renames/copies.
    pub orig_path: Option<String>,
    pub index: FileState,
    pub worktree: FileState,
}

impl StatusEntry {
    pub fn is_staged(&self) -> bool {
        self.kind != EntryKind::Untracked
            && self.kind != EntryKind::Ignored
            && self.index != FileState::Unmodified
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchStatus {
    /// Current commit; `None` before the first commit.
    pub oid: Option<String>,
    /// Branch name; `None` when HEAD is detached.
    pub head: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub branch: BranchStatus,
    pub entries: Vec<StatusEntry>,
}

impl Status {
    /// Nothing staged, modified, untracked or conflicted.
    pub fn is_clean(&self) -> bool {
        self.entries.iter().all(|e| e.kind == EntryKind::Ignored)
    }

    pub fn conflicted(&self) -> Vec<&str> {
        self.entries
            .iter()
            .filter(|e| e.kind == EntryKind::Unmerged)
            .map(|e| e.path.as_str())
            .collect()
    }

    pub fn untracked(&self) -> Vec<&str> {
        self.entries
            .iter()
            .filter(|e| e.kind == EntryKind::Untracked)
            .map(|e| e.path.as_str())
            .collect()
    }

    pub fn has_staged_changes(&self) -> bool {
        self.entries.iter().any(StatusEntry::is_staged)
    }
}

fn xy(field: &str) -> GitResult<(FileState, FileState)> {
    let mut chars = field.chars();
    match (chars.next(), chars.next()) {
        (Some(x), Some(y)) => Ok((FileState::from_char(x)?, FileState::from_char(y)?)),
        _ => Err(GitError::Parse(format!("bad XY field {field:?}"))),
    }
}

fn plain(kind: EntryKind, path: &str) -> StatusEntry {
    StatusEntry {
        kind,
        path: path.to_string(),
        orig_path: None,
        index: FileState::Unmodified,
        worktree: FileState::Unmodified,
    }
}

/// Parse NUL-separated porcelain v2 output.
pub fn parse_porcelain_v2(output: &str) -> GitResult<Status> {
    let mut status = Status::default();
    let mut records = output.split('\0');
    while let Some(rec) = records.next() {
        if rec.is_empty() {
            continue;
        }
        let bad = || GitError::Parse(format!("bad status record {rec:?}"));
        if let Some(header) = rec.strip_prefix("# ") {
            let (key, value) = header.split_once(' ').unwrap_or((header, ""));
            match key {
                "branch.oid" => {
                    status.branch.oid = (value != "(initial)").then(|| value.to_string())
                }
                "branch.head" => {
                    status.branch.head = (value != "(detached)").then(|| value.to_string())
                }
                "branch.upstream" => status.branch.upstream = Some(value.to_string()),
                "branch.ab" => {
                    for part in value.split(' ') {
                        if let Some(n) = part.strip_prefix('+') {
                            status.branch.ahead = n.parse().map_err(|_| bad())?;
                        } else if let Some(n) = part.strip_prefix('-') {
                            status.branch.behind = n.parse().map_err(|_| bad())?;
                        }
                    }
                }
                _ => {}
            }
            continue;
        }
        let (tag, rest) = rec.split_once(' ').ok_or_else(bad)?;
        match tag {
            "1" => {
                // 1 XY sub mH mI mW hH hI path
                let f: Vec<&str> = rest.splitn(8, ' ').collect();
                if f.len() != 8 {
                    return Err(bad());
                }
                let (index, worktree) = xy(f[0])?;
                status.entries.push(StatusEntry {
                    index,
                    worktree,
                    ..plain(EntryKind::Tracked, f[7])
                });
            }
            "2" => {
                // 2 XY sub mH mI mW hH hI Xscore path NUL origPath
                let f: Vec<&str> = rest.splitn(9, ' ').collect();
                if f.len() != 9 {
                    return Err(bad());
                }
                let (index, worktree) = xy(f[0])?;
                let orig = records.next().ok_or_else(bad)?;
                status.entries.push(StatusEntry {
                    index,
                    worktree,
                    orig_path: Some(orig.to_string()),
                    ..plain(EntryKind::Renamed, f[8])
                });
            }
            "u" => {
                // u XY sub m1 m2 m3 mW h1 h2 h3 path
                let f: Vec<&str> = rest.splitn(10, ' ').collect();
                if f.len() != 10 {
                    return Err(bad());
                }
                let (index, worktree) = xy(f[0])?;
                status.entries.push(StatusEntry {
                    index,
                    worktree,
                    ..plain(EntryKind::Unmerged, f[9])
                });
            }
            "?" => status.entries.push(plain(EntryKind::Untracked, rest)),
            "!" => status.entries.push(plain(EntryKind::Ignored, rest)),
            _ => return Err(bad()),
        }
    }
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_headers_and_every_record_type() {
        let out = concat!(
            "# branch.oid 1111111111111111111111111111111111111111\0",
            "# branch.head feature/x\0",
            "# branch.upstream origin/feature/x\0",
            "# branch.ab +2 -1\0",
            "1 M. N... 100644 100644 100644 aaaa bbbb src/a file.rs\0",
            "1 .D N... 100644 100644 000000 aaaa aaaa gone.txt\0",
            "2 R. N... 100644 100644 100644 aaaa bbbb R100 new name.rs\0old name.rs\0",
            "u UU N... 100644 100644 100644 100644 aaaa bbbb cccc both.rs\0",
            "? notes with space.txt\0",
            "! target/\0",
        );
        let s = parse_porcelain_v2(out).unwrap();
        assert_eq!(s.branch.head.as_deref(), Some("feature/x"));
        assert_eq!(s.branch.upstream.as_deref(), Some("origin/feature/x"));
        assert_eq!((s.branch.ahead, s.branch.behind), (2, 1));
        assert_eq!(s.entries.len(), 6);
        assert_eq!(s.entries[0].path, "src/a file.rs");
        assert_eq!(s.entries[0].index, FileState::Modified);
        assert!(s.entries[0].is_staged());
        assert_eq!(s.entries[1].worktree, FileState::Deleted);
        assert!(!s.entries[1].is_staged());
        assert_eq!(s.entries[2].kind, EntryKind::Renamed);
        assert_eq!(s.entries[2].path, "new name.rs");
        assert_eq!(s.entries[2].orig_path.as_deref(), Some("old name.rs"));
        assert_eq!(s.conflicted(), vec!["both.rs"]);
        assert_eq!(s.untracked(), vec!["notes with space.txt"]);
        assert!(!s.is_clean());
    }

    #[test]
    fn initial_and_detached_states() {
        let s = parse_porcelain_v2("# branch.oid (initial)\0# branch.head main\0").unwrap();
        assert_eq!(s.branch.oid, None);
        assert!(s.is_clean());
        let s = parse_porcelain_v2("# branch.oid abc\0# branch.head (detached)\0").unwrap();
        assert_eq!(s.branch.head, None);
    }

    #[test]
    fn malformed_records_are_errors_not_guesses() {
        assert!(parse_porcelain_v2("1 M. short\0").is_err());
        assert!(parse_porcelain_v2("z what\0").is_err());
    }
}
