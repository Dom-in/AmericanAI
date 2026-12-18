//! Where the application's data lives on this machine.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use crate::error::{BackupError, BackupResult};
use crate::paths::{ExcludeSet, root_name_problem};

/// A named app-data folder that is backed up and restored as a unit.
///
/// The `name` (not the path) is what an archive records, so a backup made on
/// one machine restores into the same logical root on another machine
/// whatever its absolute location there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataRoot {
    /// `[a-z0-9_-]{1,64}`, e.g. `workspaces`, `skills`, `attachments`.
    pub name: String,
    pub path: PathBuf,
    /// Exclusion patterns, see [`ExcludeSet`]. Use them for large or
    /// reproducible content (`target`, `node_modules`, caches).
    #[serde(default)]
    pub exclude: Vec<String>,
}

impl DataRoot {
    pub fn new(name: impl Into<String>, path: impl Into<PathBuf>) -> Self {
        Self {
            name: name.into(),
            path: path.into(),
            exclude: Vec::new(),
        }
    }

    pub fn exclude<I, S>(mut self, patterns: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.exclude.extend(patterns.into_iter().map(Into::into));
        self
    }
}

/// The live database file and the data roots.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataLayout {
    pub db_path: PathBuf,
    #[serde(default)]
    pub roots: Vec<DataRoot>,
}

impl DataLayout {
    pub fn new(db_path: impl Into<PathBuf>) -> Self {
        Self {
            db_path: db_path.into(),
            roots: Vec::new(),
        }
    }

    pub fn with_root(mut self, root: DataRoot) -> Self {
        self.roots.push(root);
        self
    }

    pub fn root(&self, name: &str) -> Option<&DataRoot> {
        self.roots.iter().find(|r| r.name == name)
    }

    /// Directory holding the database file.
    pub fn db_dir(&self) -> BackupResult<&Path> {
        self.db_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .ok_or_else(|| {
                BackupError::Invalid(format!(
                    "database path {} has no parent directory",
                    self.db_path.display()
                ))
            })
    }

    /// Reject layouts that could make a backup or a restore ambiguous:
    /// duplicate or malformed root names, invalid patterns, roots nested in
    /// one another, the database inside a root, or a root that is a drive root.
    pub fn validate(&self) -> BackupResult<()> {
        self.db_dir()?;
        if self.db_path.file_name().is_none() {
            return Err(BackupError::Invalid(
                "database path has no file name".into(),
            ));
        }
        let db = absolute(&self.db_path)?;
        let mut seen: Vec<(String, PathBuf)> = Vec::new();
        for root in &self.roots {
            if let Some(problem) = root_name_problem(&root.name) {
                return Err(BackupError::Invalid(format!(
                    "data root {:?}: {problem}",
                    root.name
                )));
            }
            ExcludeSet::new(&root.exclude)?;
            let path = absolute(&root.path)?;
            if path.parent().is_none() || path.file_name().is_none() {
                return Err(BackupError::Invalid(format!(
                    "data root {:?} must be a named directory, not a drive or filesystem root",
                    root.name
                )));
            }
            if is_within(&db, &path) {
                return Err(BackupError::Invalid(format!(
                    "the database file lies inside data root {:?}",
                    root.name
                )));
            }
            for (other_name, other_path) in &seen {
                if *other_name == root.name {
                    return Err(BackupError::Invalid(format!(
                        "duplicate data root name {:?}",
                        root.name
                    )));
                }
                if is_within(&path, other_path) || is_within(other_path, &path) {
                    return Err(BackupError::Invalid(format!(
                        "data roots {:?} and {:?} overlap",
                        other_name, root.name
                    )));
                }
            }
            seen.push((root.name.clone(), path));
        }
        Ok(())
    }
}

pub(crate) fn absolute(path: &Path) -> BackupResult<PathBuf> {
    std::path::absolute(path).map_err(|e| BackupError::io_at("resolve", path, e))
}

/// `true` if `child` equals `parent` or lies below it (lexically; ASCII
/// case-insensitive on Windows, where paths are).
pub(crate) fn is_within(child: &Path, parent: &Path) -> bool {
    let norm = |p: &Path| -> Vec<String> {
        p.components()
            .map(|c| {
                let s = c.as_os_str().to_string_lossy().into_owned();
                if cfg!(windows) { s.to_lowercase() } else { s }
            })
            .collect()
    };
    let (c, p) = (norm(child), norm(parent));
    c.len() >= p.len() && c[..p.len()] == p[..]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> PathBuf {
        std::env::temp_dir().join("aai-layout-test")
    }

    #[test]
    fn a_sane_layout_validates() {
        let b = base();
        let layout = DataLayout::new(b.join("americanai.db"))
            .with_root(
                DataRoot::new("workspaces", b.join("workspaces"))
                    .exclude(["target", "node_modules"]),
            )
            .with_root(DataRoot::new("skills", b.join("skills")));
        layout.validate().unwrap();
        assert_eq!(layout.root("skills").unwrap().path, b.join("skills"));
    }

    #[test]
    fn rejects_ambiguous_layouts() {
        let b = base();
        let db = b.join("americanai.db");
        let cases = [
            DataLayout::new(&db).with_root(DataRoot::new("Bad Name", b.join("w"))),
            DataLayout::new(&db)
                .with_root(DataRoot::new("a", b.join("w")))
                .with_root(DataRoot::new("a", b.join("x"))),
            DataLayout::new(&db)
                .with_root(DataRoot::new("a", b.join("w")))
                .with_root(DataRoot::new("b", b.join("w").join("inner"))),
            DataLayout::new(&db).with_root(DataRoot::new("all", &b)),
            DataLayout::new(&db).with_root(DataRoot::new("a", b.join("w")).exclude([""])),
        ];
        for layout in cases {
            assert!(
                matches!(layout.validate(), Err(BackupError::Invalid(_))),
                "{layout:?}"
            );
        }
    }

    #[test]
    fn is_within_is_component_wise() {
        assert!(is_within(Path::new("/a/b/c"), Path::new("/a/b")));
        assert!(is_within(Path::new("/a/b"), Path::new("/a/b")));
        assert!(!is_within(Path::new("/a/bc"), Path::new("/a/b")));
        assert!(!is_within(Path::new("/a"), Path::new("/a/b")));
    }
}
