//! Allowed roots and path resolution.
//!
//! A path is accepted only when it is absolute, has no `..` component, and,
//! after resolving every link and junction in its existing part, still lies
//! strictly inside one of the allowed roots. The part that does not exist yet
//! (a file the run is about to create, perhaps in new folders) is appended to
//! the resolved existing part, so a link cannot be hidden there.

use crate::error::{UndoError, UndoResult};
use std::path::{Component, Path, PathBuf};

/// A path that passed the checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedPath {
    /// Canonical absolute path.
    pub abs: PathBuf,
    /// The canonical root it lies in.
    pub root: PathBuf,
    /// Relative to the root, `/`-separated.
    pub rel: String,
}

impl ResolvedPath {
    pub(crate) fn abs_str(&self) -> UndoResult<&str> {
        utf8(&self.abs)
    }
    pub(crate) fn root_str(&self) -> UndoResult<&str> {
        utf8(&self.root)
    }
}

fn utf8(p: &Path) -> UndoResult<&str> {
    p.to_str()
        .ok_or_else(|| UndoError::refused(p, "path is not valid Unicode"))
}

/// The folders snapshots and restores may touch, canonicalised once.
#[derive(Debug, Clone)]
pub struct Roots {
    roots: Vec<PathBuf>,
}

impl Roots {
    /// Every root must be an existing directory.
    pub fn new(roots: &[PathBuf]) -> UndoResult<Self> {
        let mut out = Vec::with_capacity(roots.len());
        for r in roots {
            let canon = std::fs::canonicalize(r)
                .map_err(|e| UndoError::io(format!("resolving allowed root {}", r.display()), e))?;
            let meta = std::fs::metadata(&canon)
                .map_err(|e| UndoError::io(format!("inspecting root {}", canon.display()), e))?;
            if !meta.is_dir() {
                return Err(UndoError::refused(r, "allowed root is not a directory"));
            }
            utf8(&canon)?;
            out.push(canon);
        }
        Ok(Self { roots: out })
    }

    pub fn list(&self) -> &[PathBuf] {
        &self.roots
    }

    /// Check `path` and return its canonical form. See the module docs.
    pub fn resolve(&self, path: &Path) -> UndoResult<ResolvedPath> {
        if !path.is_absolute() {
            return Err(UndoError::refused(path, "path must be absolute"));
        }
        if path.components().any(|c| matches!(c, Component::ParentDir)) {
            return Err(UndoError::refused(path, "`..` is not allowed"));
        }
        utf8(path)?;

        // Deepest ancestor that exists (a dangling link counts as existing,
        // and then fails to canonicalise below, which refuses it).
        let mut existing = path;
        let mut rest: Vec<&std::ffi::OsStr> = Vec::new();
        loop {
            match std::fs::symlink_metadata(existing) {
                Ok(_) => break,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    let name = existing
                        .file_name()
                        .ok_or_else(|| UndoError::refused(path, "no existing ancestor"))?;
                    rest.push(name);
                    existing = existing
                        .parent()
                        .ok_or_else(|| UndoError::refused(path, "no existing ancestor"))?;
                }
                Err(e) => {
                    return Err(UndoError::io(
                        format!("inspecting {}", existing.display()),
                        e,
                    ));
                }
            }
        }
        let mut abs = std::fs::canonicalize(existing).map_err(|e| {
            UndoError::refused(path, format!("cannot resolve {}: {e}", existing.display()))
        })?;
        for name in rest.iter().rev() {
            abs.push(name);
        }
        if rest.is_empty() {
            let meta = std::fs::metadata(&abs)
                .map_err(|e| UndoError::io(format!("inspecting {}", abs.display()), e))?;
            if meta.is_dir() {
                return Err(UndoError::refused(path, "is a directory, not a file"));
            }
        }
        let root = self
            .roots
            .iter()
            .filter(|r| abs.starts_with(r) && abs != **r)
            .max_by_key(|r| r.components().count())
            .ok_or_else(|| UndoError::refused(path, "outside the allowed folders"))?
            .clone();
        let rel = abs
            .strip_prefix(&root)
            .map_err(|_| UndoError::refused(path, "outside the allowed folders"))?
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        utf8(&abs)?;
        Ok(ResolvedPath { abs, root, rel })
    }
}
