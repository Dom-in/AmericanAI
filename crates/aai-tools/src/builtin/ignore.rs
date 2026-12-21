//! Ignore rules and the workspace walker shared by `fs.list` and `fs.search`.
//!
//! Always ignored: `.git`, `target`, `node_modules`. In addition the
//! workspace root's `.gitignore` is honoured for the common pattern forms:
//! plain names, `*`/`?`/`**` globs, a trailing `/` for directories and a
//! leading `/` (or an inner `/`) to anchor at the root. Negations (`!`) and
//! character classes are not interpreted; nested `.gitignore` files are not read.

use crate::error::ToolError;
use crate::workspace::{ResolvedPath, Workspace};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

const ALWAYS_IGNORED_DIRS: &[&str] = &[".git", "target", "node_modules"];

#[derive(Debug, Clone)]
struct Pattern {
    glob: String,
    dir_only: bool,
    /// Match against the whole relative path instead of the basename.
    anchored: bool,
}

#[derive(Debug, Clone, Default)]
pub struct IgnoreRules {
    patterns: Vec<Pattern>,
}

impl IgnoreRules {
    /// Built-in rules plus the root `.gitignore`, if there is one.
    pub fn load(root: &Path) -> Result<Self, ToolError> {
        let mut rules = Self::defaults();
        match std::fs::read(root.join(".gitignore")) {
            Ok(bytes) => rules.add_gitignore(&String::from_utf8_lossy(&bytes)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(ToolError::io("reading .gitignore", e)),
        }
        Ok(rules)
    }

    pub fn defaults() -> Self {
        let patterns = ALWAYS_IGNORED_DIRS
            .iter()
            .map(|d| Pattern {
                glob: (*d).to_string(),
                dir_only: true,
                anchored: false,
            })
            .collect();
        Self { patterns }
    }

    pub fn add_gitignore(&mut self, text: &str) {
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with('!') {
                continue;
            }
            let dir_only = line.ends_with('/');
            let body = line.trim_end_matches('/');
            let anchored = body.contains('/');
            let glob = body.trim_start_matches('/').to_string();
            if !glob.is_empty() {
                self.patterns.push(Pattern {
                    glob,
                    dir_only,
                    anchored,
                });
            }
        }
    }

    /// Whether a workspace-relative path (forward slashes) is ignored.
    pub fn is_ignored(&self, rel: &str, is_dir: bool) -> bool {
        let base = rel.rsplit('/').next().unwrap_or(rel);
        self.patterns.iter().any(|p| {
            if p.dir_only && !is_dir {
                return false;
            }
            glob_match(&p.glob, if p.anchored { rel } else { base })
        })
    }
}

/// Glob match: `?` = one non-slash char, `*` = any run of non-slash chars, `**` = anything.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    glob_inner(&p, &t)
}

fn glob_inner(p: &[char], t: &[char]) -> bool {
    match p.first() {
        None => t.is_empty(),
        Some('*') if p.get(1) == Some(&'*') => {
            // `**/` may also match nothing.
            let rest = if p.get(2) == Some(&'/') {
                &p[3..]
            } else {
                &p[2..]
            };
            (0..=t.len()).any(|i| glob_inner(rest, &t[i..]))
        }
        Some('*') => {
            let rest = &p[1..];
            let mut i = 0;
            loop {
                if glob_inner(rest, &t[i..]) {
                    return true;
                }
                if i >= t.len() || t[i] == '/' {
                    return false;
                }
                i += 1;
            }
        }
        Some('?') => t.first().is_some_and(|c| *c != '/') && glob_inner(&p[1..], &t[1..]),
        Some(c) => t.first() == Some(c) && glob_inner(&p[1..], &t[1..]),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Dir,
    /// Symlink or junction: reported, never followed.
    Link,
}

#[derive(Debug, Clone)]
pub struct WalkEntry {
    pub abs: PathBuf,
    pub rel: String,
    pub kind: EntryKind,
    pub size: u64,
    /// When a file was last written, where the file system says so.
    pub modified: Option<std::time::SystemTime>,
}

/// Walk a directory inside the workspace in sorted order, pruning ignored
/// entries and never following links (so the walk cannot leave the sandbox).
/// Returns the relative paths of directories that could not be read.
pub fn walk(
    workspace: &Workspace,
    start: &ResolvedPath,
    rules: &IgnoreRules,
    recursive: bool,
    visit: &mut dyn FnMut(WalkEntry) -> ControlFlow<()>,
) -> Result<Vec<String>, ToolError> {
    let mut unreadable = Vec::new();
    let mut stack: Vec<PathBuf> = vec![start.abs().to_path_buf()];
    let mut first = true;
    while let Some(dir) = stack.pop() {
        let listing = match std::fs::read_dir(&dir) {
            Ok(l) => l,
            // The starting directory must be readable; deeper failures are reported, not fatal.
            Err(e) if first => {
                return Err(ToolError::io(format!("listing {}", start.display()), e));
            }
            Err(_) => {
                unreadable.push(
                    workspace
                        .relative(&dir)
                        .unwrap_or_else(|| dir.display().to_string()),
                );
                continue;
            }
        };
        first = false;
        let mut entries: Vec<(std::ffi::OsString, std::fs::DirEntry)> = Vec::new();
        for entry in listing {
            let entry = entry.map_err(|e| ToolError::io("reading directory entry", e))?;
            entries.push((entry.file_name(), entry));
        }
        entries.sort_by(|a, b| a.0.cmp(&b.0));

        let mut subdirs = Vec::new();
        for (_, entry) in entries {
            let abs = entry.path();
            let Some(rel) = workspace.relative(&abs) else {
                continue;
            };
            let file_type = entry
                .file_type()
                .map_err(|e| ToolError::io(format!("inspecting {rel}"), e))?;
            let kind = if file_type.is_symlink() {
                EntryKind::Link
            } else if file_type.is_dir() {
                EntryKind::Dir
            } else {
                EntryKind::File
            };
            if rules.is_ignored(&rel, kind == EntryKind::Dir) {
                continue;
            }
            let metadata = (kind == EntryKind::File)
                .then(|| entry.metadata().ok())
                .flatten();
            let size = metadata.as_ref().map_or(0, std::fs::Metadata::len);
            let modified = metadata.and_then(|m| m.modified().ok());
            if kind == EntryKind::Dir && recursive {
                subdirs.push(abs.clone());
            }
            if visit(WalkEntry {
                abs,
                rel,
                kind,
                size,
                modified,
            })
            .is_break()
            {
                return Ok(unreadable);
            }
        }
        // Reverse so the stack pops subdirectories in sorted order.
        stack.extend(subdirs.into_iter().rev());
    }
    Ok(unreadable)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glob_semantics() {
        assert!(glob_match("*.rs", "main.rs"));
        assert!(
            !glob_match("*.rs", "src/main.rs"),
            "* does not cross directories"
        );
        assert!(glob_match("**/*.rs", "src/deep/main.rs"));
        assert!(glob_match("**/*.rs", "main.rs"));
        assert!(glob_match("src/**", "src/a/b.txt"));
        assert!(glob_match("fo?.txt", "foo.txt"));
        assert!(!glob_match("fo?.txt", "fo/.txt"));
        assert!(glob_match("build", "build"));
        assert!(!glob_match("build", "rebuild"));
    }

    #[test]
    fn default_and_gitignore_rules() {
        let mut rules = IgnoreRules::defaults();
        rules.add_gitignore("# comment\n\n*.log\n/dist/\ndocs/generated\n!keep.log\nbuild/\n");
        assert!(rules.is_ignored("target", true));
        assert!(rules.is_ignored("crates/x/target", true));
        assert!(rules.is_ignored("web/node_modules", true));
        assert!(rules.is_ignored(".git", true));
        assert!(
            !rules.is_ignored("target", false),
            "a file named target is not the build directory"
        );
        assert!(rules.is_ignored("debug.log", false));
        assert!(rules.is_ignored("a/b/debug.log", false));
        assert!(rules.is_ignored("dist", true));
        assert!(
            !rules.is_ignored("sub/dist", true),
            "anchored pattern only matches at the root"
        );
        assert!(rules.is_ignored("docs/generated", true));
        assert!(rules.is_ignored("x/build", true));
        assert!(!rules.is_ignored("src/main.rs", false));
        assert!(!rules.is_ignored(".gitignore", false));
    }
}
