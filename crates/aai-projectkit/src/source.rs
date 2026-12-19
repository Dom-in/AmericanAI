//! Where a fact came from, and bounded, symlink-refusing reads of repository
//! files. Repository content is untrusted: it is read as data with size caps,
//! and a link that could point outside the checkout is never followed.

use crate::error::{KitResult, ProjectKitError};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::{Path, PathBuf};

/// A file and 1-based line in the repository, shown as "derived from file:line".
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SourceRef {
    /// Repository-relative path with forward slashes.
    pub file: String,
    pub line: u32,
}

impl SourceRef {
    pub fn new(file: impl Into<String>, line: u32) -> Self {
        Self {
            file: file.into(),
            line,
        }
    }

    /// `derived from <file>:<line>`.
    pub fn derived_from(&self) -> String {
        format!("derived from {}:{}", self.file, self.line)
    }
}

impl fmt::Display for SourceRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.file, self.line)
    }
}

/// A value and where it was found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sourced<T> {
    pub value: T,
    pub source: SourceRef,
}

impl<T> Sourced<T> {
    pub fn new(value: T, source: SourceRef) -> Self {
        Self { value, source }
    }
}

/// The operating system a CI job or a local check runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostOs {
    Windows,
    Linux,
    Macos,
}

impl HostOs {
    /// The OS this process runs on.
    pub fn current() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::Macos
        } else {
            Self::Linux
        }
    }

    /// The OS a GitHub Actions runner label stands for, if it names one.
    pub fn from_runner_label(label: &str) -> Option<Self> {
        let l = label.trim().to_ascii_lowercase();
        if l.starts_with("windows") || l == "win" {
            Some(Self::Windows)
        } else if l.starts_with("ubuntu") || l == "linux" {
            Some(Self::Linux)
        } else if l.starts_with("macos") || l == "macos" || l == "osx" {
            Some(Self::Macos)
        } else {
            None
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Windows => "Windows",
            Self::Linux => "Linux",
            Self::Macos => "macOS",
        }
    }
}

/// Repository-relative path with forward slashes.
pub fn rel_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// Text of a repository file read as data.
#[derive(Debug, Clone)]
pub struct RepoText {
    pub rel: String,
    pub text: String,
    /// The file was longer than the cap; `text` holds its beginning.
    pub truncated: bool,
}

/// Read `rel` under `root` with a size cap. `Ok(None)` when it does not exist.
/// A symbolic link, a path that resolves outside the checkout (through a
/// linked parent folder) or a non-file is refused, never followed. At most
/// `max_bytes + 1` bytes are read.
pub fn read_repo_text(root: &Path, rel: &str, max_bytes: usize) -> KitResult<Option<RepoText>> {
    use std::io::Read;
    if Path::new(rel).is_absolute() || rel.replace('\\', "/").split('/').any(|s| s == "..") {
        return Err(ProjectKitError::Invalid(format!(
            "{rel} is not a path inside the repository"
        )));
    }
    let path = root.join(rel);
    let meta = match std::fs::symlink_metadata(&path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_err(&path, e)),
    };
    if meta.file_type().is_symlink() {
        return Err(ProjectKitError::Invalid(format!(
            "{rel} is a symbolic link; repository links are not followed"
        )));
    }
    if !meta.is_file() {
        return Ok(None);
    }
    let real_root = std::fs::canonicalize(root).map_err(|e| io_err(root, e))?;
    let real = std::fs::canonicalize(&path).map_err(|e| io_err(&path, e))?;
    if !real.starts_with(&real_root) {
        return Err(ProjectKitError::Invalid(format!(
            "{rel} resolves outside the repository (a linked folder); it was not read"
        )));
    }
    let file = std::fs::File::open(&real).map_err(|e| io_err(&path, e))?;
    let mut bytes = Vec::new();
    file.take(max_bytes as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| io_err(&path, e))?;
    let truncated = bytes.len() > max_bytes;
    let mut end = bytes.len().min(max_bytes);
    // Cut on a character boundary.
    while end > 0 && end < bytes.len() && (bytes[end] & 0xC0) == 0x80 {
        end -= 1;
    }
    let text = String::from_utf8_lossy(&bytes[..end]).into_owned();
    Ok(Some(RepoText {
        rel: rel.replace('\\', "/"),
        text: text
            .strip_prefix('\u{FEFF}')
            .map(str::to_string)
            .unwrap_or(text),
        truncated,
    }))
}

pub(crate) fn io_err(path: &Path, e: std::io::Error) -> ProjectKitError {
    ProjectKitError::Io {
        path: path.to_path_buf(),
        message: e.to_string(),
    }
}

/// Directories never walked: version control, build output, dependencies.
const SKIP_DIRS: &[&str] = &[
    ".git",
    "target",
    "node_modules",
    "bin",
    "obj",
    ".venv",
    "venv",
    "__pycache__",
    "dist",
    "build",
    ".idea",
    ".vs",
    ".vscode",
];

/// A bounded walk of the repository: regular files only, links not followed.
#[derive(Debug, Clone, Default)]
pub struct RepoFiles {
    /// Repository-relative paths, forward slashes, sorted.
    pub files: Vec<String>,
    /// The walk stopped at the entry cap.
    pub capped: bool,
    /// Directories that could not be read.
    pub unreadable: Vec<String>,
}

impl RepoFiles {
    pub fn walk(root: &Path, max_depth: usize, max_entries: usize) -> Self {
        let mut out = Self::default();
        let mut stack: Vec<(PathBuf, usize)> = vec![(root.to_path_buf(), 0)];
        while let Some((dir, depth)) = stack.pop() {
            let entries = match std::fs::read_dir(&dir) {
                Ok(e) => e,
                Err(e) => {
                    out.unreadable
                        .push(format!("{}: {e}", rel_path(root, &dir)));
                    continue;
                }
            };
            for entry in entries {
                let entry = match entry {
                    Ok(e) => e,
                    Err(e) => {
                        out.unreadable
                            .push(format!("{}: {e}", rel_path(root, &dir)));
                        continue;
                    }
                };
                if out.files.len() >= max_entries {
                    out.capped = true;
                    break;
                }
                let Ok(ft) = entry.file_type() else {
                    out.unreadable.push(rel_path(root, &entry.path()));
                    continue;
                };
                let name = entry.file_name().to_string_lossy().into_owned();
                if ft.is_dir() {
                    if depth < max_depth && !SKIP_DIRS.contains(&name.as_str()) {
                        stack.push((entry.path(), depth + 1));
                    }
                } else if ft.is_file() {
                    out.files.push(rel_path(root, &entry.path()));
                }
            }
        }
        out.files.sort();
        out
    }

    pub fn with_extension<'a>(&'a self, ext: &'a str) -> impl Iterator<Item = &'a String> + 'a {
        self.files.iter().filter(move |f| {
            Path::new(f.as_str())
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case(ext))
        })
    }

    pub fn named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a String> + 'a {
        self.files.iter().filter(move |f| {
            f.rsplit('/')
                .next()
                .is_some_and(|n| n.eq_ignore_ascii_case(name))
        })
    }

    /// Top-level directory names that hold at least one walked file.
    pub fn top_dirs(&self) -> Vec<String> {
        let mut dirs: Vec<String> = self
            .files
            .iter()
            .filter_map(|f| f.split_once('/').map(|(d, _)| d.to_string()))
            .collect();
        dirs.dedup();
        dirs.sort();
        dirs.dedup();
        dirs
    }
}

/// Cut text to at most `max` characters on a character boundary, marking a cut.
pub fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut s: String = text.chars().take(max.saturating_sub(1)).collect();
    s.push('…');
    s
}
